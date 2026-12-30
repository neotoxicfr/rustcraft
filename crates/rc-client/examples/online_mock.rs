//! Bench of the connection encryption without online services: a fake local server sends an
//! encryption request (no `join` required, like a proxy), checks the signature of the answer,
//! switches to AES-128 CFB8, finishes the login and waits for the client's encrypted
//! acknowledgement. Then a second pass requires authentication: without a token, the client
//! must refuse cleanly.
//! `cargo run -p rc-client --example online_mock --release`

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rc_client::ids::Ids;
use rc_client::login_keys::{self, KeyPair, Opening, SERVER_NAME};
use rc_client::{Config, Event};
use rc_net::{FrameDecoder, FrameEncoder};
use rc_proto::Reader;
use rc_proto::varint::{read_varint, write_varint};

fn read_packet(s: &mut TcpStream, dec: &mut FrameDecoder) -> Result<Vec<u8>, String> {
    let mut packet = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if dec.next_packet(&mut packet).map_err(|e| e.to_string())? {
            return Ok(packet);
        }
        let n = s.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("client gone".into());
        }
        dec.push(&buf[..n]);
    }
}

fn send(s: &mut TcpStream, enc: &mut FrameEncoder, id: i32, body: &[u8]) {
    let mut p = Vec::new();
    write_varint(&mut p, id);
    p.extend_from_slice(body);
    let mut wire = Vec::new();
    enc.encode(&p, &mut wire).expect("encoding");
    s.write_all(&wire).expect("write");
}

fn server(listener: TcpListener, ids: Ids, authenticate: bool) -> Result<String, String> {
    let (mut s, _) = listener.accept().map_err(|e| e.to_string())?;
    let (mut dec, mut enc) = (FrameDecoder::new(), FrameEncoder::new());
    read_packet(&mut s, &mut dec)?; // handshake
    read_packet(&mut s, &mut dec)?; // hello
    let own = KeyPair::generate()?;
    let opening = Opening { salt: 7129, server_name: SERVER_NAME.into(), public_key: own.public.clone(), authenticate };
    let mut body = Vec::new();
    opening.write(&mut body);
    send(&mut s, &mut enc, ids.login_encryption_request, &body);
    let p = read_packet(&mut s, &mut dec)?;
    let mut r = Reader::new(&p);
    let id = read_varint(&mut r).map_err(|e| e.to_string())?;
    if id != ids.login_key {
        return Err(format!("packet {id} instead of the encryption response"));
    }
    let (client_key, signature) = login_keys::read_answer(&mut r).map_err(|e| e.to_string())?;
    let keys = login_keys::as_server(own, &opening, "AgentOnline", &client_key, &signature)?;
    send(&mut s, &mut enc, ids.login_apply_options, &[1]);
    let ack = read_packet(&mut s, &mut dec)?;
    if read_varint(&mut Reader::new(&ack)).ok() != Some(ids.login_options_applied) {
        return Err("encryption not acknowledged".into());
    }
    enc.enable_encryption(&keys.to_client);
    dec.enable_encryption(&keys.to_server);
    // Login finished (profile without properties, then the session identifier), encrypted.
    let mut fin = Vec::new();
    fin.extend_from_slice(&0x1234u128.to_be_bytes());
    rc_proto::write_str(&mut fin, "AgentOnline");
    write_varint(&mut fin, 0);
    fin.extend_from_slice(&0x5678u128.to_be_bytes());
    fin.push(0);
    send(&mut s, &mut enc, ids.login_finished, &fin);
    let ack = read_packet(&mut s, &mut dec)?;
    let id = read_varint(&mut Reader::new(&ack)).map_err(|e| e.to_string())?;
    if id != ids.login_acknowledged {
        return Err(format!("unreadable encrypted acknowledgement (packet {id})"));
    }
    Ok("signature verified, encrypted acknowledgement received and decrypted".into())
}

fn run(data: &Arc<rc_data::VersionData>, authenticate: bool) {
    let ids = Ids::resolve(data).expect("identifiers");
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = listener.local_addr().expect("port").port();
    let srv = std::thread::spawn(move || server(listener, ids, authenticate));
    let cfg = Config { host: "127.0.0.1".into(), port, name: "AgentOnline".into(), ..Default::default() };
    let session = rc_client::connect(cfg, data.clone()).expect("connection");
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Ok(ev) = session.events.recv_deadline(deadline) {
        match ev {
            Event::LoginFinished => println!("client: login finished after encryption"),
            Event::Kicked(c) => println!("client: refused: {c:?}"),
            Event::Disconnected(r) => {
                println!("client: end ({r})");
                break;
            }
            _ => {}
        }
    }
    session.link.disconnect();
    println!("server: {:?}", srv.join().expect("server thread"));
}

fn main() {
    let data = Arc::new(rc_data::load_or_prepare(rc_data::game::VERSION, |s| eprintln!("{s}")).expect("data"));
    // `serve <port> [auth]`: a single external client (the game), to see the refusal screen.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [cmd, port, rest @ ..] = args.as_slice()
        && cmd == "serve"
    {
        let listener = TcpListener::bind(("127.0.0.1", port.parse::<u16>().expect("port"))).expect("listen");
        let ids = Ids::resolve(&data).expect("identifiers");
        println!("server: {:?}", server(listener, ids, rest.first().is_some_and(|a| a == "auth")));
        return;
    }
    println!("== encryption without join required ==");
    run(&data, false);
    println!("== join required, no token ==");
    run(&data, true);
}
