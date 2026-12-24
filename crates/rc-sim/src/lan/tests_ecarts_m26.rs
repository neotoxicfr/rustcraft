//! The steps of the improved minecarts, for the guests of a local network. Fresh flat world: the 26.3
//! data cache and the client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_client::misc::{MinecartStep, Misc};
use rc_proto::varint::read_varint;
use rc_proto::{Decode, Reader};

use super::encode::EncState;
use super::tests_commands_reach_guests::host_and_guest;

/// The packet carries every step with its weight. Before: nothing was written, a guest saw these
/// carts stand still.
#[test]
fn a_guest_gets_the_steps_of_a_minecart() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m26-steps");
    let steps: Vec<MinecartStep> = [(1.25, 90.0, -45.0, 0.0), (2.5, -180.0, 22.5, 0.75)]
        .map(|(x, yaw, pitch, weight)| MinecartStep { pos: [x, -59.9, 0.5], vel: [0.4, 0.0, -x], yaw, pitch, weight })
        .into();
    let mut out = Vec::new();
    p.s.encode_event(
        &mut EncState::default(),
        &Event::Misc(Misc::MinecartSteps { id: 300, steps: steps.clone() }),
        &mut out,
    );
    let [packet] = &out[..] else { panic!("{} packets", out.len()) };
    let r = &mut Reader::new(packet);
    let int = |r: &mut Reader<'_>| read_varint(r).expect("integer");
    assert_eq!([int(r), int(r), int(r)], [p.s.peer.ids().move_minecart_along_track, 300, 2]);
    for s in &steps {
        let read: [f64; 6] = std::array::from_fn(|_| f64::decode(r).expect("position, velocity"));
        assert_eq!((&read[..3], &read[3..]), (&s.pos[..], &s.vel[..]));
        let angles = [i8::decode(r), i8::decode(r)].map(|a| f32::from(a.expect("angle")) * 360.0 / 256.0);
        assert_eq!((angles, f32::decode(r).expect("weight")), ([s.yaw, s.pitch], s.weight));
    }
    assert!(u8::decode(r).is_err(), "nothing after the steps");
    p.s.lan_close();
}
