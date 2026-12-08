use super::PadEvent;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};

pub(crate) struct Source;

impl Source {
    pub fn set_paused(&self, _paused: bool) {}
}

pub(crate) fn start() -> Option<(Source, UnboundedReceiver<PadEvent>)> {
    let (_tx, rx) = unbounded();
    Some((Source, rx))
}
