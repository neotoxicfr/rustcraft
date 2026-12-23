//! `Session::close`: a client that exits right after it (capture of the bench) has let its network
//! thread finish.

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::{Cookies, Event, Session, ids, link, protolog};

/// The server stays silent: only the cut ends the read of the network thread, which then publishes
/// the disconnection, and only after it writes what it has to report.
#[test]
fn closing_waits_for_the_last_words_of_the_network_thread() {
    let Some(data) = rc_testdata::version_data().map(Arc::new) else { return };
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let stream = TcpStream::connect(listener.local_addr().expect("address")).expect("connect");
    let (_server, _) = listener.accept().expect("accept");
    let mut input = stream.try_clone().expect("second handle");
    let ids = ids::Ids::resolve(&data).expect("packet identifiers");
    let link = Arc::new(link::Link::new(Some(stream), ids, protolog::Names::new(&data), Cookies::default()));
    let (tx, events) = crossbeam_channel::unbounded();
    let reported = Arc::new(AtomicBool::new(false));
    let done = reported.clone();
    std::thread::spawn(move || {
        for _ in 0..3 {
            let _ = tx.send(Event::HeldSlot(1)); // never read by the game
        }
        let _ = input.read(&mut [0u8; 16]);
        let _ = tx.send(Event::Disconnected(String::new()));
        done.store(true, Ordering::SeqCst);
        drop(tx);
    });
    let session = Session { events, data, link };
    assert!(session.close(Duration::from_secs(120)), "the network thread never ended");
    assert!(reported.load(Ordering::SeqCst), "closed before the network thread had reported");
}

/// Out of a world, or once the server has ended the connection: nothing to wait for.
#[test]
fn closing_without_a_connection_returns() {
    let Some(data) = rc_testdata::version_data().map(Arc::new) else { return };
    let session = Session::offline(data).expect("session");
    assert!(session.close(Duration::from_secs(120)));
}
