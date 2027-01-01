use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tokio::time::{sleep, timeout};

use super::*;
use crate::models::PreparationStep;

/// Takes 10 seconds to load. Its speaker models have numbers, and a list of what they
/// remember.
#[derive(Default)]
struct FakeLoader {
    loads: Arc<AtomicU32>,
    failures: Mutex<u32>,
}

#[derive(Debug, PartialEq)]
struct FakeSpeakers {
    number: u32,
    heard: Vec<&'static str>,
}

impl Loader for FakeLoader {
    type Voice = &'static str;
    type Speakers = FakeSpeakers;

    async fn load(&self, progress: &Progress) -> Result<(&'static str, FakeSpeakers), SpeechModelError> {
        let number = self.loads.fetch_add(1, Ordering::Relaxed) + 1;
        progress.report(downloading(0.4));
        sleep(Duration::from_secs(10)).await;
        let mut failures = self.failures.lock().unwrap();
        if *failures > 0 {
            *failures -= 1;
            return Err(SpeechModelError::Download("offline".into()));
        }
        Ok(("voice", FakeSpeakers { number, heard: Vec::new() }))
    }

    fn reset(speakers: &mut FakeSpeakers) {
        speakers.heard.clear();
    }
}

fn downloading(fraction: f64) -> ModelStatus {
    ModelStatus::Preparing { fraction, step: PreparationStep::Downloading }
}

fn pool(failures: u32) -> (Pool<FakeLoader>, Arc<AtomicU32>) {
    let loads = Arc::<AtomicU32>::default();
    (Pool::new(FakeLoader { loads: loads.clone(), failures: Mutex::new(failures) }), loads)
}

async fn number(pool: &Pool<FakeLoader>) -> u32 {
    pool.check_out().await.unwrap().1.number
}

#[tokio::test(start_paused = true)]
async fn after_the_warm_up_nobody_waits() {
    let (pool, loads) = pool(0);
    assert_eq!(*pool.status().borrow(), ModelStatus::Idle);
    pool.warm_up();
    pool.warm_up();
    pool.status().wait_for(|status| *status == ModelStatus::Ready).await.unwrap();
    pool.warm_up();
    assert!(timeout(Duration::from_millis(1), pool.check_out()).await.is_ok());
    assert_eq!(loads.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn a_model_that_comes_back_has_forgotten_everything_and_is_used_again() {
    let (pool, _) = pool(0);
    let (_, mut speakers) = pool.check_out().await.unwrap();
    speakers.heard.push("a meeting");
    drop(speakers);
    let (_, speakers) = pool.check_out().await.unwrap();
    assert_eq!(*speakers, FakeSpeakers { number: 1, heard: Vec::new() });
}

#[tokio::test(start_paused = true)]
async fn two_users_never_share_a_model() {
    let (pool, _) = pool(0);
    let (first, second) = tokio::join!(pool.check_out(), pool.check_out());
    let (first, second) = (first.unwrap().1, second.unwrap().1);
    assert_ne!(first.number, second.number);
    assert_eq!(*pool.status().borrow(), ModelStatus::Ready, "loading another one goes unnoticed");

    // One of them stays for later.
    drop((first, second));
    sleep(Duration::from_secs(1)).await;
    assert_eq!(number(&pool).await, 1);
}

#[tokio::test(start_paused = true)]
async fn a_model_that_failed_is_replaced_before_anyone_asks() {
    let (pool, loads) = pool(0);
    pool.check_out().await.unwrap().1.discard();
    sleep(Duration::from_secs(11)).await;
    let (_, speakers) = timeout(Duration::from_millis(1), pool.check_out()).await.unwrap().unwrap();
    assert_eq!((speakers.number, loads.load(Ordering::Relaxed)), (2, 2));
}

#[tokio::test(start_paused = true)]
async fn a_failure_reaches_everyone_who_waits_and_asking_again_tries_again() {
    let (pool, loads) = pool(1);
    let error = SpeechModelError::Download("offline".into());
    let (first, second) = tokio::join!(pool.check_out(), pool.check_out());
    assert_eq!(first.err(), Some(error.clone()));
    assert_eq!(second.err(), Some(error.clone()));
    assert_eq!(*pool.status().borrow(), ModelStatus::Failed(error));

    pool.warm_up();
    pool.status().wait_for(|status| *status == downloading(0.4)).await.unwrap();
    assert_eq!(number(&pool).await, 2);
    assert_eq!(loads.load(Ordering::Relaxed), 2);
}

#[tokio::test(start_paused = true)]
async fn a_model_nobody_waits_for_any_more_stays_in_the_pool() {
    let (pool, _) = pool(0);
    assert!(timeout(Duration::from_secs(5), pool.check_out()).await.is_err());
    sleep(Duration::from_secs(10)).await;
    assert_eq!(number(&pool).await, 1);
}

#[test]
fn progress_never_goes_back() {
    let (sender, status) = watch::channel(ModelStatus::Idle);
    let progress = Progress(Arc::new(sender));
    progress.report(ModelStatus::STARTING);
    progress.report(downloading(0.5));
    // A file that is downloaded again starts from 0.
    progress.report(downloading(0.2));
    assert_eq!(*status.borrow(), downloading(0.5));
    progress.report(downloading(0.6));
    assert_eq!(*status.borrow(), downloading(0.6));

    let failed = ModelStatus::Failed(SpeechModelError::Download("offline".into()));
    progress.report(failed.clone());
    assert_eq!(*status.borrow(), failed);
    progress.report(ModelStatus::STARTING);
    assert_eq!(*status.borrow(), ModelStatus::STARTING, "another try starts over");

    progress.report(ModelStatus::Ready);
    progress.report(downloading(0.9));
    progress.report(failed);
    assert_eq!(*status.borrow(), ModelStatus::Ready, "whatever comes late doesn't matter");
}
