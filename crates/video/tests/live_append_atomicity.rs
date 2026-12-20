//! MEDIUM #15 回归：`live_append_segment` 必须在 `live_lock` 临界区内
//! **先校验、后落盘**。
//!
//! 旧实现先写 `.{name}.part` + rename 覆盖目标分片，再 `window.append` 做
//! ended/重复/duration 校验；并发或窗口已结束时会覆盖既有分片文件，而
//! window.json 因 `?` 未更新，留下"文件被换、清单没变"的撕裂状态。
//!
//! 本文件直接打 `VideoStore`（不经 HTTP），因为缺陷在锁内落盘顺序；
//! HTTP handler 的无锁预检不能替代锁内权威校验。

use std::sync::Arc;

use wxlike_video::VideoStore;

fn unique_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-video-atomic-{tag}-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).expect("文件应存在")
}

/// 已结束会话再 append：不得改写既有分片或 window.json，也不得留下新分片/临时文件。
#[test]
fn ended_session_append_does_not_overwrite_files() {
    let dir = unique_dir("ended");
    let store = VideoStore::new(dir.clone());
    let channel = "ch-ended";

    store
        .live_append_segment(channel, "seg_000.ts", b"original-payload", 4000)
        .unwrap();
    store.live_end(channel).unwrap();

    let seg_path = store.live_dir(channel).join("seg_000.ts");
    let window_path = store.live_dir(channel).join("window.json");
    let seg_before = read(&seg_path);
    let window_before = read(&window_path);

    let err = store
        .live_append_segment(channel, "seg_001.ts", b"late-payload", 4000)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("already ended"),
        "已结束会话必须被拒: {err:#}"
    );

    // 既有分片与窗口状态原样保留。
    assert_eq!(read(&seg_path), seg_before, "已结束会话不得覆盖既有分片");
    assert_eq!(
        read(&window_path),
        window_before,
        "已结束会话不得改写 window.json"
    );
    // 被拒的新分片与其临时文件都不得落盘。
    assert!(
        !store.live_dir(channel).join("seg_001.ts").exists(),
        "被拒分片不得 rename 落盘"
    );
    assert!(
        !store.live_dir(channel).join(".seg_001.ts.part").exists(),
        "被拒分片不得残留临时文件"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 重复分片名顺序 append：第二次必须在校验阶段失败，不得覆盖第一次的文件。
#[test]
fn duplicate_segment_name_does_not_overwrite_existing_file() {
    let dir = unique_dir("dup");
    let store = VideoStore::new(dir.clone());
    let channel = "ch-dup";

    store
        .live_append_segment(channel, "seg_000.ts", b"first-payload", 4000)
        .unwrap();

    let seg_path = store.live_dir(channel).join("seg_000.ts");
    let window_path = store.live_dir(channel).join("window.json");
    let seg_before = read(&seg_path);
    let window_before = read(&window_path);

    let err = store
        .live_append_segment(channel, "seg_000.ts", b"second-overwrite", 4000)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("already packed"),
        "重复分片必须被拒: {err:#}"
    );

    assert_eq!(read(&seg_path), seg_before, "重复名不得覆盖既有分片字节");
    assert_eq!(
        read(&window_path),
        window_before,
        "重复 append 不得改写 window.json"
    );
    assert!(
        !store.live_dir(channel).join(".seg_000.ts.part").exists(),
        "校验失败不得残留临时文件"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 并发同名分片：全局锁串行化后恰好一个成功；盘上字节必须等于唯一胜者，
/// 失败线程不得靠"先 rename 后校验"覆盖胜者文件。
#[test]
fn concurrent_same_name_append_keeps_one_winner() {
    let dir = unique_dir("concurrent");
    let store = Arc::new(VideoStore::new(dir.clone()));
    let channel = "ch-concurrent";

    let mut handles = Vec::new();
    for i in 0..8u32 {
        let store = store.clone();
        let channel = channel.to_string();
        handles.push(std::thread::spawn(move || {
            let payload = format!("payload-{i}");
            let result = store
                .live_append_segment(&channel, "seg_000.ts", payload.as_bytes(), 4000)
                .map(|_| ())
                .map_err(|e| e.to_string());
            (i, result)
        }));
    }

    let mut winner: Option<u32> = None;
    let mut ok = 0usize;
    let mut rejected = 0usize;
    for handle in handles {
        let (i, result) = handle.join().expect("worker 线程不得 panic");
        match result {
            Ok(()) => {
                assert!(winner.is_none(), "同一分片名并发只能有一个成功");
                winner = Some(i);
                ok += 1;
            }
            Err(_) => rejected += 1,
        }
    }
    assert_eq!(ok, 1, "恰好一个线程 append 成功");
    assert_eq!(rejected, 7, "其余 7 个并发重复必须被拒");
    let winner = winner.expect("应有唯一胜者");

    // 窗口里只有一条 seg_000，且盘上字节就是胜者写入的内容。
    let window = store.live_window(channel).unwrap().expect("成功后应已建窗");
    assert_eq!(window.segments.len(), 1);
    assert_eq!(window.segments[0].name, "seg_000.ts");
    let on_disk = read(&store.live_dir(channel).join("seg_000.ts"));
    assert_eq!(
        on_disk,
        format!("payload-{winner}").as_bytes(),
        "失败线程不得在锁内先 rename 覆盖胜者文件"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// duration 非法（0）属于锁内纯校验失败：不得写分片、不得改 window.json。
#[test]
fn invalid_duration_fails_before_any_write() {
    let dir = unique_dir("duration");
    let store = VideoStore::new(dir.clone());
    let channel = "ch-duration";

    store
        .live_append_segment(channel, "seg_000.ts", b"first", 4000)
        .unwrap();
    let seg_path = store.live_dir(channel).join("seg_000.ts");
    let window_path = store.live_dir(channel).join("window.json");
    let seg_before = read(&seg_path);
    let window_before = read(&window_path);

    let err = store
        .live_append_segment(channel, "seg_001.ts", b"zero-duration", 0)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("positive"),
        "0 时长必须被拒: {err:#}"
    );

    assert_eq!(read(&seg_path), seg_before);
    assert_eq!(read(&window_path), window_before);
    assert!(!store.live_dir(channel).join("seg_001.ts").exists());
    assert!(!store.live_dir(channel).join(".seg_001.ts.part").exists());

    let _ = std::fs::remove_dir_all(&dir);
}
