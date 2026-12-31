use std::sync::Mutex;

use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;

const ENCODER: &str = "Encoder.mlmodelc/weights/weight.bin";

struct Fixture {
    server: MockServer,
    folder: TempDir,
    store: ModelStore,
    bundle: Bundle,
}

fn weights() -> Vec<u8> {
    (0..100_000_u32).map(|index| (index % 251) as u8).collect()
}

fn file(path: &str, contents: &[u8]) -> ModelFile {
    use sha2::{Digest, Sha256};

    let sha256 = Sha256::digest(contents).iter().map(|byte| format!("{byte:02x}")).collect();
    ModelFile { path: path.into(), size: contents.len() as u64, sha256 }
}

/// Not on a paused clock, where every timeout of the network would run out at once.
fn store(root: PathBuf) -> ModelStore {
    ModelStore { pauses: [Duration::from_millis(1); 2], ..ModelStore::new(root) }
}

impl Fixture {
    /// A server without any files, and the bundle it should have.
    async fn new() -> Self {
        let server = MockServer::start().await;
        let folder = tempfile::tempdir().unwrap();
        let store = store(folder.path().join("Models"));
        let bundle = Bundle {
            family: "Test",
            revision: "0123456789abcdef",
            url: format!("{}/repository", server.uri()),
            files: vec![file("config.json", b"{}"), file(ENCODER, &weights())],
        };
        Self { server, folder, store, bundle }
    }

    async fn serving() -> Self {
        let fixture = Self::new().await;
        fixture.serve("config.json", b"{}").await;
        fixture.serve(ENCODER, &weights()).await;
        fixture
    }

    async fn serve(&self, file: &str, contents: &[u8]) {
        self.respond(file, ResponseTemplate::new(200).set_body_bytes(contents)).await;
    }

    async fn respond(&self, file: &str, response: ResponseTemplate) {
        Mock::given(method("GET"))
            .and(path(format!("/repository/{file}")))
            .respond_with(response)
            .mount(&self.server)
            .await;
    }

    async fn install(&self) -> Result<PathBuf, StoreError> {
        self.store.install(&self.bundle, |_| {}).await
    }

    fn root(&self) -> PathBuf {
        self.folder.path().join("Models")
    }

    fn staged(&self, file: &str) -> PathBuf {
        let path = self.root().join(".staging-Test-01234567").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    async fn requests(&self) -> Vec<Request> {
        self.server.received_requests().await.unwrap()
    }
}

#[tokio::test]
async fn a_bundle_is_downloaded_once_with_progress() {
    let fixture = Fixture::serving().await;
    let progress = Mutex::new(Vec::new());
    let installed = fixture.store.install(&fixture.bundle, |bytes| progress.lock().unwrap().push(bytes)).await.unwrap();
    assert_eq!(installed, fixture.root().join("Test-01234567"));
    assert_eq!(fs::read(installed.join(ENCODER)).unwrap(), weights());
    let progress = progress.into_inner().unwrap();
    assert!(progress.is_sorted() && progress.last() == Some(&fixture.bundle.size()), "{progress:?}");
    assert!(!fixture.root().join(".staging-Test-01234567").exists());

    fixture.install().await.unwrap();
    assert_eq!(fixture.requests().await.len(), 2);
}

#[tokio::test]
async fn a_download_goes_on_where_an_earlier_run_stopped() {
    let fixture = Fixture::new().await;
    fs::write(fixture.staged("config.json"), "{}").unwrap();
    fs::write(fixture.staged(ENCODER), &weights()[..60_000]).unwrap();
    Mock::given(method("GET"))
        .and(path(format!("/repository/{ENCODER}")))
        .and(header("range", "bytes=60000-"))
        .respond_with(ResponseTemplate::new(206).set_body_bytes(&weights()[60_000..]))
        .mount(&fixture.server)
        .await;
    let installed = fixture.install().await.unwrap();
    assert_eq!(fs::read(installed.join(ENCODER)).unwrap(), weights());
    assert_eq!(fixture.requests().await.len(), 1);
}

#[tokio::test]
async fn a_server_that_cannot_go_on_sends_the_whole_file() {
    let fixture = Fixture::serving().await;
    fs::write(fixture.staged(ENCODER), &weights()[..60_000]).unwrap();
    let installed = fixture.install().await.unwrap();
    assert_eq!(fs::read(installed.join(ENCODER)).unwrap(), weights());
}

#[tokio::test]
async fn a_file_with_other_contents_is_never_installed() {
    let fixture = Fixture::new().await;
    fixture.serve("config.json", b"{}").await;
    fixture.serve(ENCODER, &[0; 100_000]).await;
    assert!(matches!(fixture.install().await, Err(StoreError::WrongFile { path }) if path == ENCODER));
    assert_eq!(fixture.requests().await.len(), 1 + 3, "it is tried three times");
    assert!(!fixture.root().join("Test-01234567").exists());
    assert!(!fixture.staged(ENCODER).exists(), "nobody goes on with it");
}

#[tokio::test]
async fn a_missing_file_fails_the_download() {
    let fixture = Fixture::new().await;
    fixture.serve("config.json", b"{}").await;
    assert!(matches!(fixture.install().await, Err(StoreError::Download { path, .. }) if path == ENCODER));
}

#[tokio::test]
async fn a_short_failure_of_the_server_does_not_matter() {
    let fixture = Fixture::new().await;
    fixture.serve("config.json", b"{}").await;
    let failure = Mock::given(path(format!("/repository/{ENCODER}"))).respond_with(ResponseTemplate::new(503));
    failure.up_to_n_times(2).mount(&fixture.server).await;
    fixture.serve(ENCODER, &weights()).await;
    fixture.install().await.unwrap();
}

#[tokio::test]
async fn a_damaged_install_is_repaired() {
    let fixture = Fixture::serving().await;
    let installed = fixture.install().await.unwrap();
    fs::write(installed.join(ENCODER), "short").unwrap();
    fixture.install().await.unwrap();
    assert_eq!(fs::read(installed.join(ENCODER)).unwrap(), weights());
}

#[tokio::test]
async fn files_another_program_has_are_copied_if_they_are_the_same() {
    let mut fixture = Fixture::new().await;
    fixture.serve("config.json", b"{}").await;
    let elsewhere = fixture.folder.path().join("Elsewhere");
    fs::create_dir_all(elsewhere.join(ENCODER).parent().unwrap()).unwrap();
    fs::write(elsewhere.join(ENCODER), weights()).unwrap();
    fs::write(elsewhere.join("config.json"), "[]").unwrap();
    fixture.store.elsewhere.push(elsewhere);
    let installed = fixture.install().await.unwrap();
    assert_eq!(fs::read(installed.join("config.json")).unwrap(), b"{}");
    assert_eq!(fixture.requests().await.len(), 1, "only the file that differs is downloaded");
}

#[tokio::test]
async fn two_installs_at_once_download_only_once() {
    let fixture = Fixture::serving().await;
    let other = store(fixture.root());
    let (first, second) = tokio::join!(fixture.install(), other.install(&fixture.bundle, |_| {}));
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(fixture.requests().await.len(), 2);
}

#[tokio::test]
async fn other_revisions_go_after_30_days_without_use() {
    let fixture = Fixture::serving().await;
    let day = Duration::from_secs(24 * 60 * 60);
    let used = |name: &str, days: u32| {
        let folder = fixture.root().join(name);
        fs::create_dir_all(&folder).unwrap();
        let marker = File::create(folder.join(MARKER)).unwrap();
        marker.set_modified(SystemTime::now() - day * days).unwrap();
        folder
    };
    let (old, recent) = (used("Test-aaaaaaaa", 31), used("Test-bbbbbbbb", 29));
    let (old_staging, other_family) = (used(".staging-Test-aaaaaaaa", 31), used("Other-aaaaaaaa", 31));
    let current = used("Test-01234567", 400);
    fixture.install().await.unwrap();
    assert!(!old.exists() && !old_staging.exists());
    assert!(recent.exists() && other_family.exists());
    assert!(!is_unused(&current), "using a model counts");
}
