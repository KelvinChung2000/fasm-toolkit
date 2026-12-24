use fasmpp_assemble::{Unroutable, compile, occupy};
use himbaechel_device::SearchError;
use rstest::rstest;

use crate::support::names::{COLUMN, Names, ROW, TWO_TILE, codes};

/// The cell is on line 2 and the path on line 3 of each design.
const DRIVEN: &str = "src = PAD2 {}\nn = src.Z -> TILE2/TWIN0 -> MEET\n";

const BEL: &str = "Choose another Bel, or change the `prohibit`";
const PATH: &str = "Choose another path, or change the `prohibit`";

#[rstest]
#[case::bel(
    "prohibit(PAD2)",
    "line 2: cell `src` uses Bel PAD2, which is prohibited on line 4. BEL",
    &["prohibited-site"]
)]
#[case::region(
    "prohibit(region(TILE1, TILE2))",
    "line 2: cell `src` uses Bel PAD2, which is prohibited on line 4. BEL\n\
     line 3: net `n` uses wire TILE2/PAD_OUT, which is prohibited on line 4. PATH",
    &["prohibited-site", "prohibited-wire"]
)]
#[case::wire_of_a_pip(
    "prohibit(TILE2/TWIN1)",
    "line 3: net `n` uses wire TILE2/TWIN0, which is prohibited on line 4. PATH",
    &["prohibited-wire"]
)]
#[case::wire_of_the_driver(
    "prohibit(TILE2/PAD_OUT)",
    "line 3: net `n` uses wire TILE2/PAD_OUT, which is prohibited on line 4. PATH",
    &["prohibited-wire"]
)]
#[case::node_that_ends_in_the_region(
    "prohibit(region(LAST, TILE3))",
    "line 3: net `n` uses wire TILE3/MIX_I0, which is prohibited on line 4. PATH",
    &["prohibited-wire"]
)]
#[case::pip(
    "prohibit(TILE2/TWIN0 -> MEET)",
    "line 3: net `n` uses PIP TILE2/TWIN0 -> MEET, which is prohibited on line 4. PATH",
    &["prohibited-pip"]
)]
#[case::first_of_two(
    "prohibit(TILE2/MEET)\nprohibit(region(TILE3, TILE4))",
    "line 3: net `n` uses wire TILE2/MEET, which is prohibited on line 4. PATH",
    &["prohibited-wire"]
)]
fn prohibited_part_is_not_for_the_design(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] prohibit: &str,
    #[case] fault: &str,
    #[case] expected: &[&str],
) {
    let design = fabric.design(&format!("{DRIVEN}{prohibit}\n"));
    let device = fabric.device();
    let error = compile(&design, &device).unwrap_err();
    let fault = fabric.fill(&fault.replace("BEL", BEL).replace("PATH", PATH));
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault, expected.to_vec())
    );
    assert_eq!(occupy(&design, &device).err(), Some(error));
}

#[rstest]
#[case::tie_off("GND")]
#[case::end_of_the_pip("B")]
fn constant_net_stays_out_of_the_prohibited_part(#[case] wire: &str) {
    let text = format!("prohibit(TILE/{wire})\nzero = 1'b0 -> TILE/B\n");
    let error = TWO_TILE.compiled(&text).unwrap_err();
    let fault =
        format!("line 3: net `zero` uses wire TILE/{wire}, which is prohibited on line 2. {PATH}");
    assert_eq!(error.to_string(), TWO_TILE.fill(&fault));
}

#[rstest]
#[case::region_beside_the_net("prohibit(region(TILE4, LAST))")]
#[case::other_wire("prohibit(TILE2/TAP)")]
#[case::other_pip("prohibit(TILE2/TWIN0 -> TAP)")]
#[case::other_bel("prohibit(MIX2)")]
#[case::plain_line("prohibit(region(TILE1, TILE1))\nTILE1.TWIN0>TAP")]
fn design_beside_the_prohibited_part_compiles(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] prohibit: &str,
) {
    let compiled = fabric.compiled(&format!("{DRIVEN}{prohibit}\n"));
    compiled.unwrap_or_else(|error| panic!("{error}"));
}

#[rstest]
#[case::through_a_bel(
    "prohibit(MIX2)",
    "src.Z -> TILE2/TWIN0 -> MIX2.I -> MIX2.O",
    "line 5: PIP TILE2/TAP -> TAP_OUT uses Bel MIX2, which is prohibited on line 2. BEL",
    &["prohibited-site"]
)]
#[case::one_fault_for_a_path(
    "prohibit(region(TILE1, TILE4))",
    "src.Z -> TILE2/TWIN0 -> MEET,\nTILE2/TWIN0 -> TAP",
    "line 3: cell `src` uses Bel PAD2, which is prohibited on line 2. BEL\n\
     line 5: net `n` uses wire TILE2/PAD_OUT, which is prohibited on line 2. PATH\n\
     line 6: net `n` uses wire TILE2/TAP, which is prohibited on line 2. PATH",
    &["prohibited-site", "prohibited-wire", "prohibited-wire"]
)]
fn each_statement_has_its_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] prohibit: &str,
    #[case] paths: &str,
    #[case] fault: &str,
    #[case] expected: &[&str],
) {
    let text = format!("{prohibit}\nsrc = PAD2 {{}}\nn = [\n{paths}\n]\n");
    let error = fabric.compiled(&text).unwrap_err();
    let fault = fabric.fill(&fault.replace("BEL", BEL).replace("PATH", PATH));
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault, expected.to_vec())
    );
}

#[rstest]
#[case::nothing("", None)]
#[case::wire_on_the_way("prohibit(TILE2/TWIN1)", Some(SearchError::TooLong { max_pips: 5 }.into()))]
#[case::pip_on_the_way("prohibit(TILE2/PAD_OUT -> TWIN0)", Some(SearchError::TooLong { max_pips: 5 }.into()))]
#[case::sink("prohibit(TILE3/MIX_I0)", Some(Unroutable::Prohibited))]
#[case::beside_the_way("prohibit(TILE2/TAP)\nprohibit(MIX2)", None)]
fn search_stays_out_of_the_prohibited_part(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] prohibit: &str,
    #[case] fault: Option<Unroutable>,
) {
    let device = fabric.device();
    let node = |wire| {
        let tile = device.tile(&fabric.fill("TILE2")).unwrap();
        device.node(device.wire(tile, wire).unwrap())
    };
    let occupancy = occupy(&fabric.design(&format!("{prohibit}\n")), &device).unwrap();
    let search = occupancy.search(node("PAD_OUT"), node("MEET"), 5);
    assert_eq!(search.err(), fault);
}
