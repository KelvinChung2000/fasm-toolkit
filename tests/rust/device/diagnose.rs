use fasmpp_assemble::diagnose;
use rstest::rstest;

use crate::support::names::{Names, SOURCE_FIRST, TWO_TILE};
use crate::support::program::{mix, net};

#[rstest]
#[case::nothing(mix("CLOCK = RISING"), &[])]
#[case::gap(net("pad.Z ~> TILE/MEET"), &["open-gap"])]
#[case::gap_and_fault(
    mix("CLOCK = \"BLUE\"") + &net("pad.Z ~> TILE/MEET"),
    &["unknown-option", "open-gap"]
)]
#[case::sink_that_no_other_path_reaches(
    net("pad.Z -> TILE/TWIN0\nTILE/MEET -> pad.D"),
    &["unreached-sink"]
)]
fn every_fault_is_found(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: String,
    #[case] codes: &[&str],
) {
    let found = diagnose(&fabric.design(&statements), &fabric.device());
    let found: Vec<_> = found.iter().map(|found| found.fault.code()).collect();
    assert_eq!(found, codes);
}
