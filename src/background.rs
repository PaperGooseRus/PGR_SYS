//! Одноразовая фоновая операция с уведомлением интерфейса.
use eframe::egui;
use std::{sync::mpsc::{self, Receiver, TryRecvError}, thread};

pub(crate) struct Background<T> {
    receiver: Receiver<Result<T, String>>,
}

impl<T: Send + 'static> Background<T> {
    pub fn start(
        ctx: &egui::Context,
        task: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = sender.send(task());
            ctx.request_repaint();
        });
        Self { receiver }
    }

    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Фоновая операция прервалась.".into())),
        }
    }
}
