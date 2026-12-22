use fasm::{Design, Item, MacroItem, load_design, parse_design};
use fasm_device::{RouteSearch, Unroutable, compile, elaborate, occupy, upgrade};
use rstest::rstest;
use std::fs;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, TWO_TILE, codes};

/// The instance is on line 3 and the route on line 6 of each design.
const DRIVEN: &str = "\
inst \"in\" PAD at PAD2 {
}
net \"n\" {
  route \"in\" Z -> TILE2 TWIN0 -> MEET
}
";

/// A chain of three cells whose first `ci` and all `en` are driven from the first tile.
const COPIES: &str = "\
place \"cell\" as \"u\" at MIX2, MIX3, MIX4
chain \"u\" co -> ci
inst \"src\" MIX at MIX1 {
}
inst \"in\" PAD at PAD1 {
}
net \"carry\" {
  route \"in\" Z -> TILE1 TWIN0 -> MEET -> port \"u[0]\" \"ci\"
}
net \"on\" {
  route \"src\" O -> TILE1 TAP_OUT -> port \"u[*]\" \"en\"
}
";

const WAY_OUT: &str = "Choose another path, or change the `reserve`";

#[rstest]
#[case::site(
    "reserve PAD2",
    "line 3: instance 'in' uses site PAD2, which is reserved on line 8. Choose another site, or \
     change the `reserve`",
    &["reserved-site"]
)]
#[case::region(
    "reserve TILE1 to TILE2 except PAD_OUT, TWIN0, TWIN1, MEET, MIX_I0",
    "line 3: instance 'in' uses site PAD2, which is reserved on line 8. Choose another site, or \
     change the `reserve`",
    &["reserved-site"]
)]
#[case::wire_of_a_pip(
    "reserve TILE2 TWIN1",
    "line 6: net 'n' uses wire TILE2 TWIN0, which is reserved on line 8. WAY_OUT",
    &["reserved-wire"]
)]
#[case::wire_of_the_driver(
    "reserve TILE2 PAD_OUT",
    "line 6: net 'n' uses wire TILE2 PAD_OUT, which is reserved on line 8. WAY_OUT",
    &["reserved-wire"]
)]
#[case::node_that_ends_in_the_region(
    "reserve LAST to TILE3",
    "line 6: net 'n' uses wire TILE3 MIX_I0, which is reserved on line 8. WAY_OUT",
    &["reserved-wire"]
)]
#[case::first_of_two(
    "reserve TILE2 MEET\nreserve TILE3 to TILE4",
    "line 6: net 'n' uses wire TILE2 MEET, which is reserved on line 8. WAY_OUT",
    &["reserved-wire"]
)]
fn reserved_part_is_not_for_the_design(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] reserve: &str,
    #[case] fault: &str,
    #[case] expected: &[&str],
) {
    let design = fabric.design(&format!("{DRIVEN}{reserve}\n"));
    let device = fabric.device();
    let error = compile(&design, &device).unwrap_err();
    let fault = fabric.fill(&fault.replace("WAY_OUT", WAY_OUT));
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault, expected.to_vec())
    );
    assert_eq!(occupy(&design, &device).err(), Some(error));
}

#[rstest]
#[case::tie_off(
    "reserve TILE GND",
    "line 5: net 'zero' uses wire TILE GND, which is reserved on line 3. WAY_OUT"
)]
#[case::end_of_the_pip(
    "reserve TILE B",
    "line 5: net 'zero' uses wire TILE B, which is reserved on line 3. WAY_OUT"
)]
fn constant_net_stays_out_of_the_reserved_part(#[case] reserve: &str, #[case] fault: &str) {
    let fabric = TWO_TILE;
    let net = "net \"zero\" gnd {\n  route gnd -> TILE B\n}";
    let design = fabric.design(&format!("{reserve}\n{net}\n"));
    let error = compile(&design, &fabric.device()).unwrap_err();
    let fault = fabric.fill(&fault.replace("WAY_OUT", WAY_OUT));
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fault, vec!["reserved-wire"])
    );
}

#[rstest]
#[case::region_beside_the_net("reserve TILE4 to LAST")]
#[case::free_wire("reserve TILE3 to TILE4 except MIX_I0")]
#[case::other_wire("reserve TILE2 TAP")]
#[case::other_site("reserve MIX2")]
#[case::plain_line("reserve TILE1 to TILE1\nTILE1.TWIN0>TAP")]
fn design_beside_the_reserved_part_compiles(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] reserve: &str,
) {
    let design = fabric.design(&format!("{DRIVEN}{reserve}\n"));
    let device = fabric.device();
    compile(&design, &device).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        upgrade(&design, &device).unwrap().items.last(),
        design.items.last()
    );
}

#[rstest]
#[case::through_a_site(
    "reserve MIX2",
    "net \"n\" {\n  route \"in\" Z -> TILE2 TWIN0 -> through MIX2 I O\n}",
    "line 7: PIP TAP_PIP uses site MIX2, which is reserved on line 3. Choose another site, or \
     change the `reserve`",
    &["reserved-site"]
)]
#[case::one_fault_for_a_statement(
    "reserve TILE1 to TILE4",
    "net \"n\" {\n  route \"in\" Z -> TILE2 TWIN0 -> MEET\n  route TILE2 TWIN0 -> TAP\n}",
    "line 4: instance 'in' uses site PAD2, which is reserved on line 3. Choose another site, or \
     change the `reserve`\n\
     line 7: net 'n' uses wire TILE2 PAD_OUT, which is reserved on line 3. WAY_OUT\n\
     line 8: net 'n' uses wire TILE2 TAP, which is reserved on line 3. WAY_OUT",
    &["reserved-site", "reserved-wire", "reserved-wire"]
)]
fn each_statement_has_its_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] reserve: &str,
    #[case] net: &str,
    #[case] fault: &str,
    #[case] expected: &[&str],
) {
    let instance = "inst \"in\" PAD at PAD2 {\n}";
    let design = fabric.design(&format!("{reserve}\n{instance}\n{net}\n"));
    let device = fabric.device();
    let wire = |name| {
        let tile = device.tile(&fabric.fill("TILE2")).unwrap();
        device.wire(tile, name).unwrap()
    };
    let through = device.pip(wire("TAP"), wire("TAP_OUT")).unwrap();
    let fault = (fault.replace("WAY_OUT", WAY_OUT))
        .replace("TAP_PIP", &device.pip_name(through).to_string());
    let error = compile(&design, &device).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fabric.fill(&fault), expected.to_vec())
    );
}

#[rstest]
#[case::read_from_text(false)]
#[case::built_in_code(true)]
fn placed_macro_and_its_ports_may_use_the_reserved_part(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] is_built_in_code: bool,
) {
    let items = [CELL, COPIES, "reserve TILE2 to LAST\n"].concat();
    let mut design = fabric.design(&items);
    if is_built_in_code {
        for item in &mut design.items {
            let Item::Macro(source) = item else {
                continue;
            };
            for item in &mut source.items {
                match item {
                    MacroItem::Instance(instance) => instance.span = None,
                    MacroItem::Net(net) => {
                        net.span = None;
                        net.statements
                            .iter_mut()
                            .for_each(|statement| statement.span = None);
                    }
                    _ => {}
                }
            }
        }
    }
    let device = fabric.device();
    compile(&design, &device).unwrap_or_else(|error| panic!("{error}"));
}

#[rstest]
#[case::copies_in_the_region_of_the_main_file(
    &[CELL, COPIES, "reserve TILE2 to LAST\n"].concat(),
    "",
    &[CELL, COPIES].concat()
)]
#[case::net_of_the_main_file_in_the_region_of_a_library(
    &format!("include \"library.fasmpp\"\n{DRIVEN}"),
    "reserve TILE2 to TILE2\n",
    DRIVEN
)]
#[case::net_of_a_library_in_the_region_of_the_main_file(
    "include \"library.fasmpp\"\nreserve TILE2 to TILE2\n",
    DRIVEN,
    DRIVEN
)]
#[case::nothing_from_elsewhere(
    &format!("{DRIVEN}reserve PAD3\n"),
    "",
    &format!("{DRIVEN}reserve PAD3\n")
)]
fn written_out_design_holds_no_part_to_the_reserve_of_another(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] main: &str,
    #[case] library: &str,
    #[case] parts: &str,
) {
    let folder = tempfile::tempdir().unwrap();
    let files = [("top.fasmpp", main), ("library.fasmpp", library)];
    let design = load_design(&fabric.write_files(folder.path(), &files)).unwrap();
    let device = fabric.device();
    let written = |design: &Design| elaborate(design, &device).unwrap().to_string();
    let text = written(&design);
    assert_eq!(text, written(&fabric.design(parts)));
    let [before, after] = [design, parse_design(&text).unwrap()]
        .map(|design| compile(&design, &device).unwrap_or_else(|error| panic!("{error}")));
    assert_eq!(before, after);
}

#[rstest]
#[case::net_in_the_region("->", "reserve TILE1 TWIN0", "reserved-wire")]
#[case::gap("~>", "reserve PAD3", "open-gap")]
fn reserve_is_left_out_only_from_a_design_that_compiles(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] link: &str,
    #[case] reserve: &str,
    #[case] code: &'static str,
) {
    let copies = COPIES.replace("-> MEET", &format!("{link} MEET"));
    let design = fabric.design(&format!("{CELL}{copies}{reserve}\n"));
    let device = fabric.device();
    let error = elaborate(&design, &device).unwrap_err();
    assert_eq!(codes(&error), [code]);
    assert_eq!(compile(&design, &device).unwrap_err(), error);
}

#[rstest]
#[case::own_file("", "reserve PAD2", None)]
#[case::file_that_is_included("reserve PAD2", "", Some("line 4: instance 'in' uses"))]
fn reservation_binds_the_file_that_states_it(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] in_main: &str,
    #[case] in_library: &str,
    #[case] fault: Option<&str>,
) {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, items: &str| {
        let text = format!("fasmpp 2\ndesign \"d\" part \"PART\"\n{items}\n");
        let path = folder.path().join(name);
        fs::write(&path, fabric.fill(&text)).unwrap();
        path
    };
    write("library.fasmpp", in_library);
    let main = write(
        "top.fasmpp",
        &format!("include \"library.fasmpp\"\n{DRIVEN}{in_main}"),
    );
    let design = load_design(&main).unwrap();
    let error = compile(&design, &fabric.device()).err();
    let error = error.map(|error| error.to_string());
    match fault {
        Some(fault) => assert!(error.unwrap().starts_with(fault)),
        None => assert_eq!(error, None),
    }
}

#[rstest]
#[case::site(
    "reserve MISSING_SITE",
    "the device has no site 'MISSING_SITE'",
    "unknown-site"
)]
#[case::tile(
    "reserve ELSEWHERE TAP",
    "the device has no tile 'ELSEWHERE'",
    "unknown-tile"
)]
#[case::wire(
    "reserve TILE1 NOWHERE",
    "tile TILE1 has no wire 'NOWHERE'",
    "unknown-wire"
)]
#[case::corner(
    "reserve TILE1 to ELSEWHERE",
    "the device has no tile 'ELSEWHERE'",
    "unknown-tile"
)]
#[case::free_wire(
    "reserve LAST to LAST except TAP",
    "no tile between LAST and LAST has the wire 'TAP'. Remove it from the wires after `except`",
    "unknown-except-wire"
)]
fn reserved_part_that_is_not_there_is_a_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] reserve: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let error = compile(&fabric.design(&format!("{reserve}\n")), &fabric.device()).unwrap_err();
    let fault = fabric.fill(&format!("line 3: {fault}"));
    assert_eq!((error.to_string(), codes(&error)), (fault, vec![code]));
}

#[rstest]
#[case::nothing("", None)]
#[case::wire_on_the_way("reserve TILE2 TWIN1", Some(Unroutable::TooLong { max_pips: 5 }))]
#[case::sink("reserve TILE3 MIX_I0", Some(Unroutable::Reserved))]
#[case::site("reserve TILE2 TAP\nreserve MIX2", None)]
fn search_stays_out_of_the_reserved_part(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] reserve: &str,
    #[case] fault: Option<Unroutable>,
) {
    let device = fabric.device();
    let node = |wire| {
        let tile = device.tile(&fabric.fill("TILE2")).unwrap();
        device.node(device.wire(tile, wire).unwrap())
    };
    let occupancy = occupy(&fabric.design(&format!("{reserve}\n")), &device).unwrap();
    let search = RouteSearch::new(node("PAD_OUT"), node("MEET"), &occupancy, 5);
    assert_eq!(search.err(), fault);
}
