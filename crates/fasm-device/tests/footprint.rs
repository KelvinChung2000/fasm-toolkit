use fasm_device::{DesignError, PinDirection, anchors, compile, footprint};
use rstest::rstest;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, anchored, codes};

/// Every site of the grid that has a name in both fabrics.
const SITES: &str = "MIX0 MIX1 PAD1 MIX2 PAD2 MIX3 PAD3 MIX4 PAD4 LAST_SITE";

/// The faults of a copy that fits, but is not connected yet.
const OPEN: [&str; 2] = ["open-gap", "unconnected-port"];

/// A macro `m` that places `inner`, which is a macro anchored at a `MIX` in the first inner tile.
fn around(inner: &str, place: &str) -> String {
    let inner = anchored(inner).replace("macro m<", "macro inner<");
    let outer = "macro m<hub> {\ninst hub = PAD(PAD1) {\n}\n";
    format!("{inner}{outer}inst c = inner({place})\n}}\n")
}

/// A macro `m` with two copies that nothing joins yet.
fn gap_between_copies() -> String {
    let ends = "port i = a.I0 {\n}\nport o = a.O {\n}";
    let parts = "inst p = PAD(PAD3) {\n}\ninst c = end([MIX2, MIX4])\n\
                 net in {\np.Z ~> c[0].i\n}\nnet link = c[0].o ~> c[1].i";
    let ends = anchored(ends).replace("macro m<", "macro end<");
    ends + &anchored(parts).replace("MIX(MIX1)", "MIX(MIX3)")
}

impl Names {
    fn anchors_of_m(&self, source: &str) -> Result<Vec<String>, DesignError> {
        let device = self.device();
        let sites = anchors("m", &self.design(source), &device)?;
        Ok(sites
            .into_iter()
            .map(|site| device.site_name(site).to_owned())
            .collect())
    }

    fn fits(&self, source: &str, site: &str) -> bool {
        let items = format!("{source}inst u = m({site})\n");
        match compile(&self.design(&items), &self.device()) {
            Ok(_) => true,
            Err(error) => codes(&error).iter().all(|code| OPEN.contains(code)),
        }
    }
}

#[rstest]
#[case::tiles_of_two_types_with_the_same_site(anchored(""), "MIX0 MIX1 MIX2 MIX3 MIX4")]
#[case::pin_of_a_port(anchored("port p = a.I0 as n {\n}"), "MIX1 MIX2 MIX3 MIX4")]
#[case::cell(CELL.replace("macro cell<", "macro m<"), "MIX1 MIX2 MIX3 MIX4")]
#[case::site_in_another_tile(anchored("inst b = PAD(PAD3) {\n}"), "MIX0 MIX1 MIX2")]
#[case::site_of_another_type(anchored("inst b = MIX(MIX2) {\n}"), "MIX0 MIX1 MIX2 MIX3")]
#[case::wire_of_a_route(
    anchored("inst p = PAD(PAD2) {\n}\nnet n {\np.Z -> TILE2/TWIN0 -> TAP\n}"),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::wire_of_a_pip(
    anchored(
        "inst p = PAD(PAD2) {\n}\nnet n {\noutpin p.Z\npip TILE2/PAD_OUT -> TWIN0\npip TILE2/TWIN0 -> TAP\n}"
    ),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::wire_after_a_gap(anchored("net n {\na.O ~> TILE2/TAP\n}"), "MIX1 MIX2 MIX3")]
#[case::wire_that_tiles_of_two_types_have(
    anchored("port p = TILE2/MEET as n {\noutpin a.O\n}"),
    "MIX1 MIX2 MIX3 MIX4"
)]
#[case::wire_of_a_port(anchored("port p = TILE2/TAP as n {\noutpin a.O\n}"), "MIX1 MIX2 MIX3")]
#[case::site_of_a_through_step(
    anchored("inst p = PAD(PAD2) {\n}\nnet n {\np.Z -> TILE2/TWIN0 -> TAP -> MIX2(I -> O)\n}"),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::tile_before_the_anchor(
    anchored("inst p = PAD(PAD1) {\n}\nnet n {\np.Z -> TILE1/TWIN0 -> TAP\n}").replace("MIX1", "MIX2"),
    "MIX2 MIX3 MIX4"
)]
#[case::route_whose_wire_leads_elsewhere(
    anchored("inst b = MIX(MIX2) {\n}\nnet n {\na.O -> TILE1/TAP_OUT -> b.I1\n}"),
    "MIX1"
)]
#[case::route_whose_wire_leads_to_the_next_tile(
    anchored(
        "inst p = PAD(PAD1) {\n}\ninst b = MIX(MIX2) {\n}\n\
              net n {\np.Z -> TILE1/TWIN0 -> MEET -> b.I0\n}"
    ),
    "MIX1 MIX2 MIX3"
)]
#[case::route_after_a_gap(
    anchored("inst b = MIX(MIX2) {\n}\nnet n {\na.O ~> TILE1/TWIN0 -> MEET -> b.I0\n}"),
    "MIX1 MIX2 MIX3"
)]
#[case::gap_between_copies_in_the_macro(gap_between_copies(), "MIX2 MIX3")]
#[case::site_of_a_nested_copy(around("", "MIX2"), "PAD1 PAD2 PAD3")]
#[case::wire_of_a_port_of_a_nested_copy(
    around("port p = TILE2/TAP as n {\noutpin a.O\n}", "MIX1"),
    "PAD1 PAD2 PAD3"
)]
fn anchors_are_the_sites_where_a_copy_fits(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] source: String,
    #[case] sites: &str,
) {
    let found = fabric.anchors_of_m(&source).unwrap();
    assert_eq!(found.join(" "), fabric.fill(sites));
    let fits: Vec<_> = (SITES.split(' '))
        .filter(|site| fabric.fits(&source, site))
        .collect();
    assert_eq!(fits.join(" "), sites);
}

#[rstest]
#[case::unknown_macro(
    CELL.to_owned(),
    "no macro is called 'm'. The macros are cell",
    "unknown-macro"
)]
#[case::no_macros(
    String::new(),
    "no macro is called 'm'. There are no macros",
    "unknown-macro"
)]
#[case::unknown_wire(
    anchored("net n {\npip TILE1/TYPO -> TAP\n}"),
    "line 7: tile TILE1 has no wire 'TYPO'",
    "unknown-wire"
)]
#[case::site_of_another_type_than_the_text_says(
    anchored("inst b = MIX(PAD1) {\n}"),
    "line 6: site PAD1 is a PAD, not a MIX",
    "wrong-site-type"
)]
#[case::route_without_a_path(
    anchored("net n {\na.O -> TILE1/TWIN0\n}"),
    "line 7: no PIP leads from TILE1/TAP_OUT to TILE1/TWIN0. Write the steps to one of the PIPs that drive TILE1/TWIN0: TILE1/PAD_OUT -> TWIN0",
    "no-pip-for-step"
)]
#[case::nested_copy_that_does_not_fit(
    around("inst b = PAD(PAD3) {\n}", "MIX4"),
    "line 6 (via inst m/c on line 12): site PAD3 of copy 'm/c' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
    "outside-grid"
)]
fn anchors_need_a_macro_that_fits_where_it_is_written(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: String,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let error = fabric.anchors_of_m(&items).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fabric.fill(fault), vec![code])
    );
}

#[rstest]
#[case::cell(
    CELL.replace("macro cell<", "macro m<"),
    "MIX3",
    "MIX3 PAD3",
    &["TILE3 PAD_OUT -> TWIN0", "TILE3 TWIN0 -> MEET"]
)]
#[case::path_through_a_site(
    "macro m<p> {\ninst p = PAD(PAD1) {\n}\nnet n {\n\
     p.Z -> TILE1/TWIN0 -> TAP -> MIX1(I -> O)\n}\n}\n".to_owned(),
    "PAD2",
    "PAD2 MIX2",
    &["TILE2 PAD_OUT -> TWIN0", "TILE2 TWIN0 -> TAP", "TILE2 TAP -> TAP_OUT"]
)]
#[case::nested_copy(
    around("net n {\npip TILE1/PAD_OUT -> TWIN0\nb.Z -> TILE1/TWIN0 -> MEET\n}\n\
            inst b = PAD(PAD1) {\n}", "MIX2"),
    "PAD3",
    "PAD3 MIX4 PAD4",
    &["TILE4 PAD_OUT -> TWIN0", "TILE4 TWIN0 -> MEET"]
)]
fn footprint_has_the_sites_and_pips_of_a_copy(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] source: String,
    #[case] anchor: &str,
    #[case] sites: &str,
    #[case] pips: &[&str],
) {
    let device = fabric.device();
    let anchor = device.site(&fabric.fill(anchor)).unwrap();
    let found = footprint("m", anchor, &fabric.design(&source), &device)
        .unwrap_or_else(|error| panic!("{error}"));
    let names: Vec<_> = (found.sites.iter())
        .map(|&site| device.site_name(site))
        .collect();
    assert_eq!(names.join(" "), fabric.fill(sites));
    let names = found.pips.iter().map(|&pip| device.pip_name(pip));
    let names: Vec<_> = names.map(|name| name.to_string()).collect();
    assert_eq!(
        names,
        pips.iter().map(|pip| fabric.fill(pip)).collect::<Vec<_>>()
    );
}

/// The ports of `m` at the second inner tile as `name wire direction`.
#[rstest]
#[case::output_pin("port p = a.O as n {\n}", "p TAP_OUT out")]
#[case::input_pin("port p = a.I0 as n {\n}", "p MIX_I0 in")]
#[case::input_pin_that_the_macro_drives(
    "inst b = PAD(PAD1) {\n}\nport p = b.D as n {\nb.Z -> TILE1/TWIN0 -> b.D\n}",
    "p MEET out"
)]
#[case::wire_that_the_macro_drives(
    "port p = TILE1/TAP_OUT as n {\na.O -> TILE1/TAP_OUT\n}",
    "p TAP_OUT out"
)]
#[case::wire_of_a_constant_net("port p = TILE1/TWIN0 as n 1'b0 {\n}", "p TWIN0 out")]
#[case::wire_that_a_net_outside_drives(
    "port p = TILE1/TWIN0 as n {\nTILE1/TWIN0 -> MEET\n}",
    "p TWIN0 in"
)]
#[case::order_of_the_text("port z = a.I1 {\n}\nport b = a.O {\n}", "z MIX_I1 in, b TAP_OUT out")]
#[case::ports_of_a_nested_copy(
    "inst c = cell(MIX2)\n\
     port i = TILE2/MIX_I1 {\nTILE2/MIX_I1 -> c.en\n}\n\
     port j = TILE2/MIX_I0 {\nTILE2/MIX_I0 -> c.ci\n}\n\
     port o = TILE2/MEET {\nc.co -> TILE2/MEET\n}",
    "i MIX_I1 in, j MIX_I0 in, o MEET out"
)]
fn port_has_its_wire_and_its_direction(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] parts: &str,
    #[case] ports: &str,
) {
    let device = fabric.device();
    let design = fabric.design(&[CELL, &anchored(parts)].concat());
    let anchor = device.site(&fabric.fill("MIX2")).unwrap();
    let found = footprint("m", anchor, &design, &device).unwrap_or_else(|error| panic!("{error}"));
    let tile = match parts.contains("cell") {
        true => "TILE3",
        false => "TILE2",
    };
    let tile = device.tile(&fabric.fill(tile)).unwrap();
    let expected: Vec<_> = (ports.split(", "))
        .map(|port| {
            let [name, wire, direction] = port.split(' ').collect::<Vec<_>>().try_into().unwrap();
            let direction = match direction {
                "in" => PinDirection::Input,
                _ => PinDirection::Output,
            };
            (name, device.wire(tile, wire).unwrap(), direction)
        })
        .collect();
    let found: Vec<_> = (found.ports.iter())
        .map(|port| (port.name.as_str(), port.wire, port.direction))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
#[case::site_where_it_does_not_fit(
    "",
    "PAD2",
    "line 3: the anchor MIX1 of copy 'm' cannot move to PAD2, which has another place in its tile. Choose MIX2",
    "anchor-site"
)]
#[case::part_that_does_not_fit(
    "inst b = PAD(PAD2) {\n}",
    "MIX4",
    "line 6: site PAD2 of copy 'm' moves to tile LAST, which has no such site. Choose another site for the copy",
    "moved-site-missing"
)]
#[case::fault_of_a_part(
    "net n {\na.O -> TILE1/TWIN0\n}",
    "MIX2",
    "line 7: no PIP leads from TILE2/TAP_OUT to TILE2/TWIN0. Write the steps to one of the PIPs that drive TILE2/TWIN0: TILE2/PAD_OUT -> TWIN0",
    "no-pip-for-step"
)]
#[case::open_route(
    "net n {\na.O ~> TILE1/TWIN0\n}",
    "MIX2",
    "line 7: the path from m/a.O to TILE2/TWIN0 is open. Run `route` to fill it, or write its steps",
    "open-gap"
)]
fn footprint_of_a_faulty_copy(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] parts: &str,
    #[case] anchor: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let device = fabric.device();
    let anchor = device.site(&fabric.fill(anchor)).unwrap();
    let design = fabric.design(&anchored(parts));
    let error = footprint("m", anchor, &design, &device).unwrap_err();
    assert_eq!(
        (error.to_string(), codes(&error)),
        (fabric.fill(fault), vec![code])
    );
}
