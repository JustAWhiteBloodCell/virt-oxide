//! Memory typed into VM Settings: units, and the checks on what's typed.

use vo_core::memory::{
    MAX_MEMORY_KIB, MIN_MEMORY_KIB, MemoryError, memory_text, memory_warning, parse_memory,
};

const MIB: u64 = 1024;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;

#[test]
fn memory_can_be_typed_in_any_unit() {
    for (text, kib) in [
        ("4 GiB", 4 * GIB),
        ("4GiB", 4 * GIB),
        ("4 gib", 4 * GIB),
        ("4G", 4 * GIB),
        ("4 GB", 4 * GIB),
        ("4gb", 4 * GIB),
        ("1.5 GiB", GIB + GIB / 2),
        ("1,5 GB", GIB + GIB / 2),
        ("4096", 4 * GIB),
        ("4096 MiB", 4 * GIB),
        ("4096MB", 4 * GIB),
        ("4,096 MB", 4 * GIB),
        ("768 M", 768 * MIB),
        ("2 TiB", 2 * TIB),
        ("2TB", 2 * TIB),
        ("  8 GiB  ", 8 * GIB),
        ("4194304 KiB", 4 * GIB),
    ] {
        assert_eq!(parse_memory(text), Ok(kib), "{text:?}");
    }
}

#[test]
fn typed_memory_is_rounded_to_a_whole_mib() {
    assert_eq!(parse_memory("1.3 GiB"), Ok(1331 * MIB));
    assert_eq!(parse_memory("1000.4"), Ok(1000 * MIB));
}

#[test]
fn what_isnt_an_amount_of_memory_is_refused_with_a_reason() {
    assert_eq!(parse_memory(""), Err(MemoryError::Empty));
    assert_eq!(parse_memory("   "), Err(MemoryError::Empty));
    assert_eq!(parse_memory("lots"), Err(MemoryError::NotANumber));
    assert_eq!(parse_memory("GiB"), Err(MemoryError::NotANumber));
    assert_eq!(parse_memory("-2 GiB"), Err(MemoryError::NotANumber));
    assert_eq!(parse_memory("1.2.3"), Err(MemoryError::NotANumber));
    assert_eq!(
        parse_memory("4 GHz"),
        Err(MemoryError::UnknownUnit("GHz".into()))
    );
}

#[test]
fn too_little_or_too_much_memory_is_refused() {
    assert!(matches!(
        parse_memory("128 MiB"),
        Err(MemoryError::TooSmall { bare: None, .. })
    ));
    assert!(matches!(
        parse_memory("0"),
        Err(MemoryError::TooSmall { .. })
    ));
    assert_eq!(parse_memory("256 MiB"), Ok(MIN_MEMORY_KIB));
    assert_eq!(parse_memory("16 TiB"), Ok(MAX_MEMORY_KIB));
    assert_eq!(parse_memory("17 TiB"), Err(MemoryError::TooBig));
    assert_eq!(parse_memory("99999999999999 GiB"), Err(MemoryError::TooBig));
}

#[test]
fn a_bare_small_number_suggests_gib() {
    let err = parse_memory("8").unwrap_err();
    assert_eq!(
        err,
        MemoryError::TooSmall {
            kib: 8 * MIB,
            bare: Some("8".into())
        }
    );
    let text = err.to_string();
    assert!(text.contains("Did you mean 8 GiB?"), "{text}");
    assert!(
        !parse_memory("8 MiB")
            .unwrap_err()
            .to_string()
            .contains("Did you mean"),
        "a unit was given, so it was meant"
    );
}

#[test]
fn the_field_shows_memory_so_it_reads_back_the_same() {
    for (kib, text) in [
        (4 * GIB, "4 GiB"),
        (1536 * MIB, "1536 MiB"),
        (512 * MIB, "512 MiB"),
        (2 * TIB, "2 TiB"),
        (1536 * GIB, "1536 GiB"),
    ] {
        assert_eq!(memory_text(kib), text);
        assert_eq!(parse_memory(text), Ok(kib), "{text} reads back");
    }
}

#[test]
fn memory_near_or_past_the_hosts_is_cautioned() {
    let host = Some(32 * GIB);
    assert_eq!(memory_warning(8 * GIB, host), None);
    assert_eq!(
        memory_warning(24 * GIB, host),
        None,
        "exactly three quarters"
    );
    let tight = memory_warning(28 * GIB, host).expect("little left for the host");
    assert!(tight.contains("32 GiB"), "{tight}");
    let over = memory_warning(64 * GIB, host).expect("more than the host has");
    assert!(over.contains("More than this host's 32 GiB"), "{over}");
    assert_eq!(memory_warning(64 * GIB, None), None, "host unknown");
}
