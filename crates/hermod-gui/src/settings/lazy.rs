//! The modal and its native controls live only on the UI thread.
//! Workers return data. Closing the modal drops every outstanding
//! callback immediately, even if a driver never answers.
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

pub(super) struct Pages<T>(Vec<OnceCell<T>>);
impl<T> Pages<T> {
    pub fn new(count: usize) -> Self {
        Self((0..count).map(|_| OnceCell::new()).collect())
    }

    pub fn visit(&self, index: usize, build: impl FnOnce() -> T) {
        self.0[index].get_or_init(build);
    }

    pub fn visited(&self) -> impl Iterator<Item = &T> {
        self.0.iter().filter_map(OnceCell::get)
    }
}

type Finish = Box<dyn FnOnce()>;
thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
    static WAITING: RefCell<HashMap<u64, Finish>> = RefCell::new(HashMap::new());
}

fn deliver(id: u64) {
    let callback = WAITING.with(|pending| pending.borrow_mut().remove(&id));
    if let Some(finish) = callback {
        finish();
    }
}

#[derive(Default)]
pub(crate) struct Queries(RefCell<HashMap<usize, u64>>);

impl Queries {
    fn register(&self, page: usize, finish: Finish) -> u64 {
        let id = NEXT.with(|next| {
            next.set(next.get() + 1);
            next.get()
        });
        let old = self.0.borrow_mut().insert(page, id);
        WAITING.with(|waiting| {
            let mut waiting = waiting.borrow_mut();
            if let Some(old) = old {
                waiting.remove(&old);
            }
            waiting.insert(id, finish);
        });
        id
    }

    pub fn fetch<T: Send + 'static>(
        &self,
        page: usize,
        read: impl FnOnce() -> T + Send + 'static,
        update: impl FnOnce(T) -> usize + 'static,
    ) {
        self.spawn(page, read, update, |id| {
            wxdragon::app::call_after(Box::new(move || deliver(id)));
            wxdragon::app::wake_up_idle();
        });
    }

    fn spawn<T: Send + 'static>(
        &self,
        page: usize,
        read: impl FnOnce() -> T + Send + 'static,
        update: impl FnOnce(T) -> usize + 'static,
        post: impl FnOnce(u64) + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let started = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        let id = self.register(
            page,
            Box::new(move || {
                if let Ok(data) = rx.try_recv() {
                    let count = update(data);
                    tracing::debug!(
                        page,
                        count,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "Settings list ready"
                    );
                }
            }),
        );
        std::thread::spawn(move || {
            if tx.send(read()).is_ok() {
                post(id);
            }
        })
    }

    pub fn close(&self) {
        WAITING.with(|waiting| {
            let mut waiting = waiting.borrow_mut();
            for (_, id) in self.0.borrow_mut().drain() {
                waiting.remove(&id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn first_focus_and_cancel_need_no_provider_reply() {
        let pages = Pages::new(10);
        let queries = Queries::default();
        let mut held = Vec::new();
        for i in [1, 2, 3, 5, 7] {
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let ui = std::thread::current().id();
            let worker = queries.spawn(
                i,
                move || {
                    assert_ne!(std::thread::current().id(), ui);
                    wait.recv().unwrap();
                },
                |_| panic!("updated a closed dialog"),
                |_| panic!("posted after cancellation"),
            );
            held.push((release, worker));
        }
        pages.visit(0, || "Talking");
        pages.visit(0, || panic!("rebuilt the page and discarded edits"));
        assert_eq!(pages.visited().copied().collect::<Vec<_>>(), ["Talking"]);
        queries.close();
        for (release, worker) in held {
            release.send(()).unwrap();
            worker.join().unwrap();
        }
    }

    #[test]
    fn direct_output_and_reverse_results_are_scoped_to_the_page_and_opening() {
        let pages = Pages::new(10);
        pages.visit(2, || "Output");
        assert_eq!(pages.visited().count(), 1);
        let queries = Queries::default();
        let previous = queries.register(2, Box::new(|| panic!("stale reply")));
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        let latest = queries.register(2, Box::new(move || seen.set(seen.get() + 1)));
        deliver(latest);
        deliver(previous);
        deliver(latest);
        queries.close();
        assert_eq!(count.get(), 1);
    }
}
