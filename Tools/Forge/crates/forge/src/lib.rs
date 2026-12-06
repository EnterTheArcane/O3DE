// SPDX-License-Identifier: Apache-2.0 OR MIT

pub mod apple_bundle;
mod assets;
pub mod autogen;
pub mod discovery;
pub mod files;
pub mod frontend;
pub mod generators;
pub mod ide;
pub mod install;
mod ispc;
mod launcher;
pub mod model;
pub mod ninja;
pub mod packages;
pub use forge_process as process;
pub mod project;
pub mod python;
mod sdk;
pub mod settings;
pub mod spdx;
pub mod testing;
pub mod toolchain;
pub mod watch;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn parallel_batches<T: Sync, R: Send>(
    items: &[T],
    minimum_batch: usize,
    work: impl Fn(&[T]) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let worker_limit = if cfg!(target_os = "linux") { 8 } else { 4 };
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get().min(worker_limit))
        .min(items.len().div_ceil(minimum_batch));
    if workers < 2 {
        return Ok(vec![work(items)?]);
    }
    std::thread::scope(|scope| {
        let work = &work;
        let tasks: Vec<_> = items
            .chunks(items.len().div_ceil(workers))
            .map(|batch| scope.spawn(move || work(batch)))
            .collect();
        tasks
            .into_iter()
            .map(|task| task.join().expect("batch worker panicked"))
            .collect()
    })
}
