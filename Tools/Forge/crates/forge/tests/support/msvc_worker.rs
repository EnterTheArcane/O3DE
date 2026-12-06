// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs::File;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use forge::Result;
use forge::toolchain::{Architecture, Toolchain};

pub struct MsvcWorker {
    client: SocketAddr,
    _worker: ChildProcess,
    _coordinator: ChildProcess,
}

impl MsvcWorker {
    pub fn start(scratch: &Path, capacity: usize, arm64: bool) -> Result<Self> {
        let on_demand = std::env::var_os("FORGE_TEST_ON_DEMAND_INPUTS").is_some();
        Self::start_with_inputs(scratch, capacity, arm64, on_demand)
    }

    pub fn start_with_inputs(
        scratch: &Path,
        capacity: usize,
        arm64: bool,
        on_demand: bool,
    ) -> Result<Self> {
        let server =
            std::env::var_os("FORGE_TEST_SERVER").ok_or("set FORGE_TEST_SERVER to forge-server")?;
        let x64 = Toolchain::for_architecture(Architecture::X64)?;
        let sockets = [
            TcpListener::bind("127.0.0.1:0")?,
            TcpListener::bind("127.0.0.1:0")?,
        ];
        let [client, worker] = sockets.each_ref().map(TcpListener::local_addr);
        let (client, worker_address) = (client?, worker?);
        drop(sockets);
        let coordinator = ChildProcess(
            Command::new(&server)
                .args([
                    "coordinator",
                    "--listen",
                    &client.to_string(),
                    "--worker-listen",
                    &worker_address.to_string(),
                    "--max-cache-bytes",
                    &capacity.to_string(),
                ])
                .arg("--storage")
                .arg(scratch.join("Cache"))
                .stdout(Stdio::null())
                .spawn()?,
        );
        wait_until_ready(client)?;
        let mut worker = Command::new(&server);
        worker
            .args([
                "worker",
                "--coordinator",
                &format!("http://{worker_address}"),
                "--platform",
                "Toolchain=MsvcTest",
                "--jobs",
                "2",
            ])
            .arg("--work-directory")
            .arg(scratch.join("Worker"))
            .arg("--tool")
            .arg(format!("msvc-x64={}", x64.cpp.display()));
        if arm64 {
            let tools = Toolchain::for_architecture(Architecture::A64)?;
            worker
                .arg("--tool")
                .arg(format!("msvc-a64={}", tools.cpp.display()));
        }
        if let Some(observer) = std::env::var_os("FORGE_TEST_COMPILER_OBSERVER") {
            worker.arg("--compiler-observer").arg(observer);
        }
        if on_demand {
            worker
                .arg("--on-demand-inputs")
                .env("NO_COLOR", "1")
                .stderr(File::create(scratch.join("Worker.log"))?);
        }
        let worker = ChildProcess(worker.spawn()?);
        Ok(Self {
            client,
            _coordinator: coordinator,
            _worker: worker,
        })
    }

    pub fn client(&self) -> SocketAddr {
        self.client
    }
}

struct ChildProcess(Child);

impl Drop for ChildProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_until_ready(address: SocketAddr) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("test coordinator did not start".into())
}
