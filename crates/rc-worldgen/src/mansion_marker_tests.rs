//! Mobs of the mansion's markers: what each takes from the region's randomness before the next
//! marker draws. Game data absent: test skipped, except `RUSTCRAFT_OPT_REQUIRE=1`.

use super::*;
use crate::decor_region::DecoChunk;
use crate::structure::tests::world_data;

/// Warrior then group of allays in one chunk: the warrior's two doubles and two floats come before
/// the draw of the number of allays, and its mark tells where they start. On a chunk where that
/// number differs from the one drawn without them.
#[test]
fn a_warrior_draws_before_the_number_of_allays() {
    let Some(w) = world_data() else { return };
    let piece = TemplPiece {
        location: "minecraft:woodland_mansion/1x1_a1".into(),
        pos: Mutex::new([0; 3]),
        mirror: Mirror::None,
        rot: Rot::None,
        pivot: [0; 3],
        procs: Arc::default(),
        kind: TKind::Mansion,
    };
    let mut told_apart = 0;
    for cx in 0..32 {
        let mut chunks: Vec<DecoChunk> =
            (0..9).map(|i| DecoChunk::new(cx + i % 3 - 1, i / 3 - 1, -64, 384)).collect();
        let nine: [&mut DecoChunk; 9] =
            chunks.iter_mut().collect::<Vec<_>>().try_into().unwrap_or_else(|_| unreachable!("nine chunks"));
        let mut r = Region::new(nine, &w.blocks, 63, 1);
        let mut by_hand = r.region_rng.clone();
        let without_the_warrior = by_hand.clone().next_int_bounded(3) + 1;
        let start = by_hand.state();
        for _ in 0..2 {
            by_hand.next_double();
        }
        by_hand.next_float();
        by_hand.next_float();
        let expected = by_hand.next_int_bounded(3) + 1;

        let zone = BBox { min: [cx * 16, -64, 0], max: [cx * 16 + 15, 319, 15] };
        let mut rng = DecoRng::legacy(1);
        let at = [cx * 16 + 8, 70, 8];
        data_marker(&mut r, &piece, "Warrior", at, &mut rng, zone);
        data_marker(&mut r, &piece, "Group of Allays", at, &mut rng, zone);

        let placed = &chunks[4].entities;
        let id = |e: &Nbt| e.get("id").and_then(Nbt::as_str).unwrap_or_default().to_owned();
        assert_eq!(id(&placed[0]), "minecraft:vindicator");
        assert!(placed[1..].iter().all(|e| id(e) == "minecraft:allay"));
        assert_eq!(placed.len() as i32 - 1, expected, "allays of chunk {cx}");
        let from = placed[0].get("rc_finalize_structure").and_then(|m| m.get("random"));
        assert_eq!(from, Some(&Nbt::LongArray(start)));
        told_apart += i32::from(expected != without_the_warrior);
    }
    assert!(told_apart > 5, "no chunk tells the two orders apart");
}
