// 主线程任务队列。
//
// 背景：IPC 的 HTTP 线程**不能**直接触碰 il2cpp。`Thread::main_thread().schedule()`
// 内部会在调用者线程上创建 `SendOrPostCallback` 托管委托，HTTP 线程上做这件事
// 等于「从非游戏线程分配托管对象」，Boehm GC 会直接 `Fatal error in GC:
// Collecting from unknown thread`。
//
// 因此这里只做纯 Rust 的投递：闭包进队列，主线程每帧（GameSystem.Update 的 hook
// 里）取出执行，结果再回传。投递与等待都在 Rust 侧，不碰托管堆。

use std::any::Any;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;

use once_cell::sync::Lazy;

type Job = Box<dyn FnOnce() -> Box<dyn Any + Send> + Send>;
type Slot = (Job, mpsc::Sender<Box<dyn Any + Send>>);

static QUEUE: Lazy<Mutex<VecDeque<Slot>>> = Lazy::new(|| Mutex::new(VecDeque::new()));

/// 把闭包丢给主线程执行并等待结果。只允许在非主线程调用。
/// 超时（4 秒）或队列里没人消费时返回 None。
pub fn run_on_main<T, F>(task: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_back((
            Box::new(move || Box::new(task()) as Box<dyn Any + Send>),
            tx,
        ));
        if queue.len() > 64 {
            queue.pop_front();
        }
    }
    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(value) => value.downcast::<T>().ok().map(|boxed| *boxed),
        Err(_) => None,
    }
}

/// 主线程每帧调用：把排队的闭包就地执行。
pub fn drain() {
    loop {
        let slot = {
            let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            queue.pop_front()
        };
        let Some((job, tx)) = slot else { break };
        let reply = job();
        let _ = tx.send(reply);
    }
}

pub fn pending() -> usize {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).len()
}