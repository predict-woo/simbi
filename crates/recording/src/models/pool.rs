//! Loaded models, so that nobody waits for them when a recording starts.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::{ModelStatus, SpeechModelError};

/// Loads both models.
pub(super) trait Loader: Send + Sync + 'static {
    /// Remembers nothing, so everybody uses the same one.
    type Voice: Clone + Send;
    /// Remembers what it heard, so it belongs to one user at a time.
    type Speakers: Send;

    fn load(
        &self,
        progress: &Progress,
    ) -> impl Future<Output = Result<(Self::Voice, Self::Speakers), SpeechModelError>> + Send;

    fn reset(speakers: &mut Self::Speakers);
}

/// Tells how far loading is. It never goes back, and once the models are ready they
/// stay so: another copy of one is loaded unnoticed.
#[derive(Clone)]
pub(super) struct Progress(Arc<watch::Sender<ModelStatus>>);

impl Progress {
    pub fn report(&self, new: ModelStatus) {
        self.0.send_if_modified(|current| {
            let goes_on = match (&*current, &new) {
                (ModelStatus::Ready, _) => false,
                (ModelStatus::Preparing { fraction: before, .. }, ModelStatus::Preparing { fraction, .. }) => {
                    fraction > before
                }
                _ => *current != new,
            };
            if goes_on {
                *current = new;
            }
            goes_on
        });
    }
}

type Answer<L> = Result<(<L as Loader>::Voice, Borrowed<<L as Loader>::Speakers>), SpeechModelError>;

enum Command<L: Loader> {
    WarmUp,
    CheckOut(oneshot::Sender<Answer<L>>),
}

pub(super) struct Pool<L: Loader> {
    commands: mpsc::UnboundedSender<Command<L>>,
    status: watch::Receiver<ModelStatus>,
}

impl<L: Loader> Clone for Pool<L> {
    fn clone(&self) -> Self {
        Self { commands: self.commands.clone(), status: self.status.clone() }
    }
}

impl<L: Loader> Pool<L> {
    pub fn new(loader: L) -> Self {
        let (commands, received) = mpsc::unbounded_channel();
        let (status_sender, status) = watch::channel(ModelStatus::default());
        let progress = Progress(Arc::new(status_sender));
        let (returns, returned) = mpsc::unbounded_channel();
        let loader = Arc::new(loader);
        let task = Task {
            loader,
            progress,
            returns,
            voice: None,
            idle: None,
            waiting: VecDeque::new(),
            loading: None,
            started: Instant::now(),
        };
        tokio::spawn(task.run(received, returned));
        Self { commands, status }
    }

    pub fn status(&self) -> watch::Receiver<ModelStatus> {
        self.status.clone()
    }

    pub fn warm_up(&self) {
        self.send(Command::WarmUp);
    }

    pub async fn check_out(&self) -> Answer<L> {
        let (answer, answered) = oneshot::channel();
        self.send(Command::CheckOut(answer));
        answered.await.expect("the pool lives as long as its handles and answers everyone")
    }

    fn send(&self, command: Command<L>) {
        assert!(self.commands.send(command).is_ok(), "the pool lives as long as its handles");
    }
}

type Loaded<L> = Result<(<L as Loader>::Voice, <L as Loader>::Speakers), SpeechModelError>;

struct Task<L: Loader> {
    loader: Arc<L>,
    progress: Progress,
    returns: mpsc::UnboundedSender<Option<L::Speakers>>,
    voice: Option<L::Voice>,
    /// At most one: a second one is only needed while a recording and an import run at
    /// the same time.
    idle: Option<L::Speakers>,
    waiting: VecDeque<oneshot::Sender<Answer<L>>>,
    loading: Option<tokio::task::JoinHandle<Loaded<L>>>,
    started: Instant,
}

impl<L: Loader> Task<L> {
    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command<L>>,
        mut returned: mpsc::UnboundedReceiver<Option<L::Speakers>>,
    ) {
        loop {
            self.serve();
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Command::WarmUp) if self.idle.is_none() && self.voice.is_none() => self.load(),
                    Some(Command::WarmUp) => {}
                    Some(Command::CheckOut(answer)) => self.waiting.push_back(answer),
                    None => return,
                },
                Some(returned) = returned.recv() => match returned {
                    Some(mut speakers) => {
                        L::reset(&mut speakers);
                        self.idle.get_or_insert(speakers);
                    }
                    // The next recording shouldn't have to wait for another one.
                    None if self.idle.is_none() => self.load(),
                    None => {}
                },
                loaded = finished(&mut self.loading) => {
                    self.loading = None;
                    self.finish_loading(loaded);
                }
            }
        }
    }

    fn serve(&mut self) {
        self.waiting.retain(|answer| !answer.is_closed());
        if self.waiting.is_empty() {
            return;
        }
        let (Some(voice), Some(speakers)) = (&self.voice, self.idle.take()) else { return self.load() };
        let borrowed = Borrowed { value: Some(speakers), owner: self.returns.clone() };
        if let Some(answer) = self.waiting.pop_front() {
            // Goes back by itself if nobody waits for it any more.
            _ = answer.send(Ok((voice.clone(), borrowed)));
        }
        self.serve();
    }

    fn load(&mut self) {
        if self.loading.is_none() {
            self.progress.report(ModelStatus::STARTING);
            self.started = Instant::now();
            let (loader, progress) = (self.loader.clone(), self.progress.clone());
            self.loading = Some(tokio::spawn(async move { loader.load(&progress).await }));
        }
    }

    fn finish_loading(&mut self, loaded: Loaded<L>) {
        match loaded {
            Ok((voice, speakers)) => {
                tracing::info!("loading the speech models took {:.1} s", self.started.elapsed().as_secs_f64());
                self.voice = Some(voice);
                self.idle.get_or_insert(speakers);
                self.progress.report(ModelStatus::Ready);
            }
            Err(error) => {
                tracing::error!("the speech models aren't available: {error:?}");
                self.progress.report(ModelStatus::Failed(error.clone()));
                for answer in self.waiting.drain(..) {
                    _ = answer.send(Err(error.clone()));
                }
            }
        }
    }
}

async fn finished<T>(
    loading: &mut Option<tokio::task::JoinHandle<Result<T, SpeechModelError>>>,
) -> Result<T, SpeechModelError> {
    match loading {
        Some(loading) => loading.await.unwrap_or_else(|panic| Err(SpeechModelError::Load(panic.to_string()))),
        None => std::future::pending().await,
    }
}

/// A model out of the pool. Dropping it gives it back.
pub(crate) struct Borrowed<T> {
    /// `None` once it is discarded.
    value: Option<T>,
    owner: mpsc::UnboundedSender<Option<T>>,
}

impl<T> Borrowed<T> {
    /// Makes sure that nobody gets this one again, because it failed.
    pub fn discard(self) {
        let mut this = self;
        this.value = None;
    }
}

impl<T> Deref for Borrowed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.as_ref().expect("it is here until this is dropped")
    }
}

impl<T> DerefMut for Borrowed<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().expect("it is here until this is dropped")
    }
}

impl<T> Drop for Borrowed<T> {
    fn drop(&mut self) {
        // The pool may be gone when the app quits.
        _ = self.owner.send(self.value.take());
    }
}

#[cfg(test)]
mod tests;
