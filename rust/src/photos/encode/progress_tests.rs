use super::{
    tests::{png, profiled_png},
    *,
};
use crate::jsenv::Env;
use std::{fs, io::Seek};

fn capture(log: &fs::File) -> io::Result<tracing::subscriber::DefaultGuard> {
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(log.try_clone()?)
        .finish();
    Ok(tracing::subscriber::set_default(subscriber))
}

fn read(mut log: fs::File) -> io::Result<String> {
    log.rewind()?;
    let mut text = String::new();
    log.read_to_string(&mut text)?;
    Ok(text)
}

#[tokio::test]
async fn concurrent_copies_count_once_after_verification_and_on_restart() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), dir.path()).expect("config");
    let album = cfg.photos_dir.join("private-album");
    fs::create_dir_all(&album)?;
    fs::write(album.join("portrait.png"), png(&RgbaImage::new(401, 10)))?;
    fs::write(album.join("small.png"), png(&RgbaImage::new(20, 10)))?;
    fs::write(album.join("broken.jpg"), b"invalid")?;
    fs::write(album.join("notes.txt"), b"ignore")?;
    let log = tempfile::tempfile()?;
    let _guard = capture(&log)?;
    let first = Arc::new(Library::scan(&cfg, None, None)?);
    let mut queue = Pipeline::new(2);
    queue.reconcile(first.clone(), false);
    queue.dispatch();
    assert_eq!(queue.running.len(), 2);
    queue.completed().await;
    queue.reconcile(first.clone(), false);
    queue.completed().await;
    assert_eq!(queue.progress.processed, 0);
    let ready = Arc::new(Library::scan(&cfg, Some(&first), None)?);
    queue.reconcile(ready.clone(), false);
    queue.reconcile(ready.clone(), true);
    assert_eq!(queue.progress.processed, 1);
    let mut warm = Pipeline::new(2);
    warm.reconcile(Arc::new(Library::scan(&cfg, None, None)?), false);
    assert!(warm.pending.is_empty());
    assert_eq!(warm.progress, queue.progress);
    fs::remove_file(album.join("portrait.png"))?;
    queue.reconcile(Arc::new(Library::scan(&cfg, Some(&ready), None)?), false);

    let text = read(log)?;
    assert_eq!(text.matches("scanning photo folders").count(), 2);
    assert_eq!(text.matches("photo processing").count(), 4);
    assert!(text.contains(
        "discovered=3 processed=0 skipped=2 remaining=1 variants_ready=0 variants_required=2"
    ));
    assert_eq!(
        text.matches(
            "discovered=3 processed=1 skipped=2 remaining=0 variants_ready=2 variants_required=2"
        )
        .count(),
        2
    );
    assert!(text.contains("discovered=2 processed=0 skipped=2 remaining=0"));
    assert!(!text.contains("retry"));
    for private in [
        "private-album",
        "portrait",
        "broken",
        dir.path().to_str().expect("path"),
    ] {
        assert!(!text.contains(private));
    }
    Ok(())
}

#[tokio::test]
async fn failed_jobs_remain_outstanding_across_retries_and_source_changes() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), dir.path()).expect("config");
    let log = tempfile::tempfile()?;
    let _guard = capture(&log)?;
    let mut queue = Pipeline::new(2);
    let absent = Arc::new(Library::scan(&cfg, None, None)?);
    queue.reconcile(absent.clone(), false);
    queue.reconcile(absent.clone(), true);
    fs::create_dir_all(&cfg.photos_dir)?;
    let path = cfg.photos_dir.join("sensitive.png");
    fs::write(&path, profiled_png(vec![0; 256]))?;
    let writes = crate::photos::Writes::default();
    let staged = Arc::new(Library::scan(&cfg, Some(&absent), Some(&writes))?);
    assert!(staged.photos.is_empty());
    queue.reconcile(staged.clone(), false);
    assert_eq!(queue.progress.skipped, 1);
    let first = Arc::new(Library::scan(&cfg, Some(&staged), None)?);
    for retry in [false, true] {
        queue.reconcile(first.clone(), retry);
        queue.dispatch();
        assert_eq!(queue.running.len(), 2);
        queue.completed().await;
        queue.completed().await;
        queue.reconcile(first.clone(), false);
        assert_eq!(queue.progress.remaining(), 1);
    }
    queue.reconcile(first.clone(), true);
    fs::write(&path, png(&RgbaImage::new(401, 10)))?;
    // Both stale jobs can return Ok without publishing anything.
    for job in queue.pending.drain(..) {
        job.run(&first)?;
    }
    let next = Arc::new(Library::scan(&cfg, Some(&first), None)?);
    queue.reconcile(next.clone(), false);
    assert_eq!(queue.progress.variants_ready, 0);
    queue.pending.pop_front().expect("webp").run(&next)?;
    let partial = Arc::new(Library::scan(&cfg, Some(&next), None)?);
    queue.reconcile(partial.clone(), false);
    assert_eq!(queue.progress.variants_ready, 1);
    assert_eq!(queue.progress.processed, 0);
    queue.pending.pop_front().expect("avif").run(&partial)?;
    queue.reconcile(Arc::new(Library::scan(&cfg, Some(&partial), None)?), false);
    assert_eq!(queue.progress.processed, 1);
    let text = read(log)?;
    assert_eq!(text.matches("waiting for photo folders").count(), 1);
    assert_eq!(text.matches("will retry automatically").count(), 1);
    assert_eq!(text.matches("processed=1").count(), 1);
    assert!(!text.contains("sensitive"));
    Ok(())
}

#[test]
fn large_batches_report_steps_and_a_final_total() -> io::Result<()> {
    let log = tempfile::tempfile()?;
    let _guard = capture(&log)?;
    let mut queue = Pipeline::new(2);
    queue.progress.discovered = 100;
    queue.progress.variants_required = 400;
    for ready in 0..400 {
        queue.progress.variants_ready = ready;
        queue.progress.processed = ready / 4;
        queue.report_progress(false);
    }
    queue.progress.variants_ready = 400;
    queue.progress.processed = 100;
    queue.report_progress(true);
    queue.report_progress(true);
    let text = read(log)?;
    assert_eq!(text.matches("photo processing").count(), 11);
    assert!(text.contains("processed=100 skipped=0 remaining=0"));
    Ok(())
}
