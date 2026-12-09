//! 集成测试辅助：本机回环假 HTTP 服务（真实 TCP + 真实 `wxlike-client-native`
//! 传输栈，不是 mock trait）。
//!
//! 只用于 `crates/ffi/tests/` 下的 CoreHandle 成功路径测试：起一个随机端口的
//! 单线程 HTTP 服务，对所有请求回固定 200 JSON，并记录命中的请求行、请求头与
//! 原始 body，供断言"请求真的发出去了 / 鉴权头在 / 分片字节与 sha256 头在"。

// 共享测试辅助：core_handle / event_sink / client / round2_gaps 等集成测试目标
// 各只用到其中一部分字段与方法；`cargo clippy --all-targets` 按目标分别做
// dead-code 分析，会对未被当前目标引用的共享项误报，故在本测试辅助模块内统一允许。
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 一条被假服务记录的请求。
#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    /// 小写头名 → 头值（保留原始值）。
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RecordedRequest {
    /// 大小写不敏感取请求头。
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k == &name)
            .map(|(_, v)| v.as_str())
    }

    /// body 的 UTF-8 字符串形式（测试请求都是 JSON / base64 文本）。
    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// 回环假服务：所有请求回 `response_body`（200 application/json）。
pub struct FakeHttp {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
}

impl FakeHttp {
    /// 绑定 `127.0.0.1:0` 并在后台线程 accept。
    pub fn start(response_body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 回环端口");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (requests_thread, stop_thread) = (requests.clone(), stop.clone());
        std::thread::Builder::new()
            .name("ffi-test-fake-http".to_string())
            .spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _peer)) => {
                            // Winsock 与 BSD 的差异：**accept 出来的 socket 继承监听
                            // socket 的非阻塞位**（Windows），而 POSIX 不继承。监听
                            // socket 为了能边等边看 stop 已经设成非阻塞，若不在这里
                            // 显式改回阻塞，Windows 上第一次 `read` 就大概率拿到
                            // WouldBlock，请求行被记成空串、body 根本没读，服务端提前
                            // 回包并关闭 → 客户端写 body 撞 RST → 分片上传被判成可重试
                            // 网络错误。UBUNTU/macOS 不继承，所以这个坑只在 Windows 上
                            // 偶发（数据恰好已在内核缓冲时又能读到）。
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 4096];
                            // 先读到头部结束。
                            let mut header_end = None;
                            while header_end.is_none() {
                                match stream.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        buf.extend_from_slice(&chunk[..n]);
                                        if let Some(pos) =
                                            buf.windows(4).position(|w| w == b"\r\n\r\n")
                                        {
                                            header_end = Some(pos + 4);
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                            let (header_bytes, body_so_far) = match header_end {
                                Some(end) => (buf[..end].to_vec(), buf[end..].to_vec()),
                                None => (buf.clone(), Vec::new()),
                            };
                            let header_text = String::from_utf8_lossy(&header_bytes);
                            let mut lines = header_text.lines();
                            let request_line = lines.next().unwrap_or("");
                            let mut parts = request_line.split_whitespace();
                            let method = parts.next().unwrap_or("").to_string();
                            let path = parts.next().unwrap_or("").to_string();
                            // 连请求行都没读到（对端连接后立刻关闭 / 读超时）：这不是
                            // 一条请求，记下来只会让 hit_paths 出现空串、把真正的
                            // "请求没到" 与 "到了但没解析" 混在一起。
                            if method.is_empty() || path.is_empty() {
                                continue;
                            }
                            let mut headers = Vec::new();
                            let mut content_length = 0usize;
                            for line in lines {
                                if let Some((name, value)) = line.split_once(':') {
                                    let name = name.trim().to_ascii_lowercase();
                                    let value = value.trim().to_string();
                                    if name == "content-length" {
                                        content_length = value.parse().unwrap_or(0);
                                    }
                                    headers.push((name, value));
                                }
                            }
                            // 按 Content-Length 把 body 读全（POST/PUT 有 body）。
                            let mut req_body = body_so_far;
                            while req_body.len() < content_length {
                                match stream.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => req_body.extend_from_slice(&chunk[..n]),
                                    Err(_) => break,
                                }
                            }
                            requests_thread.lock().unwrap().push(RecordedRequest {
                                method,
                                path,
                                headers,
                                body: req_body,
                            });
                            let header = format!(
                                "HTTP/1.1 200 OK\r\n\
                                 Content-Type: application/json\r\n\
                                 Content-Length: {}\r\n\
                                 Connection: close\r\n\
                                 \r\n",
                                response_body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(response_body.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn fake http");
        Self {
            addr,
            requests,
            stop,
        }
    }

    /// 服务根地址，传给 `CoreHandle::open` 的 `base_url`。
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// 已命中的请求路径（按到达顺序）。
    pub fn hit_paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }

    /// 全部已记录请求（方法/头/body）。
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// 最后一条请求。
    pub fn last(&self) -> Option<RecordedRequest> {
        self.requests.lock().unwrap().last().cloned()
    }
}

impl Drop for FakeHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}
