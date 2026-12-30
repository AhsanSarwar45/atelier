//! A loopback listener lives only as long as the test fixture that owns it.
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub(crate) struct TestServer {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    pub(crate) fn start(address: &str, serve: impl Fn(TcpStream) + Send + 'static) -> Self {
        Self::serve(TcpListener::bind(address).unwrap(), serve)
    }

    pub(crate) fn serve(listener: TcpListener, serve: impl Fn(TcpStream) + Send + 'static) -> Self {
        let address = listener.local_addr().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let thread = thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                serve(stream);
            }
        });
        Self {
            address,
            stopping,
            thread: Some(thread),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Wake accept without polling while the fixture is idle.
        let _ = TcpStream::connect(self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn dropping_an_idle_server_releases_its_port() {
    let server = TestServer::start("127.0.0.1:0", |_| {});
    let address = server.address;
    drop(server);
    assert!(TcpStream::connect(address).is_err());
}
