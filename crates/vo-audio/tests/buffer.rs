//! The guest's sound turned into what the host's device plays (Will asked
//! for sound in the console).

use vo_audio::{Buffer, MAX_DELAY};

fn played(b: &mut Buffer, n: usize) -> Vec<f32> {
    let mut out = vec![9.; n];
    b.fill(&mut out);
    out
}

#[test]
fn the_same_format_plays_sample_for_sample() {
    let mut b = Buffer::new(48_000, 2);
    b.start(48_000, 2);
    b.push(&[16384, -16384, 8192, 0]);
    assert_eq!(played(&mut b, 4), [0.5, -0.5, 0.25, 0.]);
    // Then silence, not old sound or noise.
    assert_eq!(played(&mut b, 2), [0., 0.]);
}

#[test]
fn a_device_at_another_rate_plays_for_as_long() {
    // A second of a 48 kHz guest on a 44.1 kHz device.
    let second: Vec<i16> = (0..48_000).flat_map(|i| [(i % 1000) as i16; 2]).collect();
    // Played as it arrives, 10 ms at a time.
    let mut b = Buffer::new(44_100, 2);
    b.start(48_000, 2);
    let mut frames = 0;
    for chunk in second.chunks(960) {
        b.push(chunk);
        frames += b.len() / 2;
        {
            let n = b.len();
            played(&mut b, n)
        };
    }
    assert!((44_050..=44_150).contains(&frames), "{frames} frames");
}

#[test]
fn a_ramp_stays_a_ramp_when_resampled() {
    let mut b = Buffer::new(24_000, 1);
    b.start(48_000, 1);
    let ramp: Vec<i16> = (0..100).map(|i| i * 100).collect();
    b.push(&ramp);
    let out = {
        let n = b.len();
        played(&mut b, n)
    };
    assert_eq!(out.len(), 50);
    assert!(out.windows(2).all(|w| w[1] > w[0]), "{out:?}");
}

#[test]
fn stereo_is_mixed_down_for_a_mono_device_and_repeated_for_surround() {
    let mut mono = Buffer::new(48_000, 1);
    mono.start(48_000, 2);
    mono.push(&[16384, 0]);
    assert_eq!(played(&mut mono, 1), [0.25]);
    let mut surround = Buffer::new(48_000, 6);
    surround.start(48_000, 2);
    surround.push(&[16384, -16384]);
    assert_eq!(played(&mut surround, 6), [0.5, -0.5, 0.5, -0.5, 0.5, -0.5]);
}

#[test]
fn the_guests_volume_and_mute_apply() {
    let mut b = Buffer::new(48_000, 1);
    b.start(48_000, 1);
    b.set_volume(0.5);
    b.push(&[16384, 16384]);
    assert_eq!(played(&mut b, 1), [0.25]);
    b.set_muted(true);
    assert_eq!(played(&mut b, 1), [0.]);
}

#[test]
fn sound_that_falls_behind_is_dropped_to_stay_in_step() {
    let mut b = Buffer::new(48_000, 2);
    b.start(48_000, 2);
    // Two seconds arrive with nothing played: only the newest is kept.
    let two: Vec<i16> = (0..96_000).flat_map(|i| [i as i16; 2]).collect();
    b.push(&two);
    assert_eq!(b.len(), (MAX_DELAY * 48_000.) as usize * 2);
    let last = *two.last().unwrap();
    let out = {
        let n = b.len();
        played(&mut b, n)
    };
    assert_eq!(*out.last().unwrap(), f32::from(last) / 32768.);
}
