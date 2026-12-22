use fasm_device::{DesignError, PinDirection, anchors, compile, footprint};
use rstest::rstest;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, anchored, codes};

/// Every site of the grid that has a name in both fabrics.
const SITES: &str = "MIX0 MIX1 PAD1 MIX2 PAD2 MIX3 PAD3 MIX4 PAD4 LAST_SITE";

/// The faults of a copy that fits, but is not connected yet.
const OPEN: [&str; 3] = ["open-gap", "open-chain", "unconnected-port"];

/// A macro `m` that places `inner`, which is a macro anchored at a `MIX` in the first inner tile.
fn around(inner: &str, place: &str) -> String {
    let inner = anchored(inner).replace("\"m\"", "\"inner\"");
    let outer = "macro \"m\" anchor \"hub\" {\ninst \"hub\" PAD at PAD1 {\n}\n";
    format!("{inner}{outer}place \"inner\" as \"c\" at {place}\n}}\n")
}

/// A macro `m` with two copies that nothing joins yet.
fn open_chain() -> String {
    let ends = "net \"i\" port \"i\" at \"a\" I0 {\n}\nnet \"o\" port \"o\" at \"a\" O {\n}";
    let parts = "inst \"p\" PAD at PAD3 {\n}\nplace \"end\" as \"c\" at MIX2, MIX4\n\
                 net \"in\" {\nroute \"p\" Z ~> port \"c[0]\" \"i\"\n}\nchain \"c\" o -> i";
    let ends = anchored(ends).replace("\"m\"", "\"end\"");
    ends + &anchored(parts).replace("MIX at MIX1", "MIX at MIX3")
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
        let items = format!("{source}place \"m\" as \"u\" at {site}\n");
        match compile(&self.design(&items), &self.device()) {
            Ok(_) => true,
            Err(error) => codes(&error).iter().all(|code| OPEN.contains(code)),
        }
    }
}

#[rstest]
#[case::tiles_of_two_types_with_the_same_site(anchored(""), "MIX0 MIX1 MIX2 MIX3 MIX4")]
#[case::pin_of_a_port(
    anchored("net \"n\" port \"p\" at \"a\" I0 {\n}"),
    "MIX1 MIX2 MIX3 MIX4"
)]
#[case::cell(CELL.replace("\"cell\"", "\"m\""), "MIX1 MIX2 MIX3 MIX4")]
#[case::site_in_another_tile(anchored("inst \"b\" PAD at PAD3 {\n}"), "MIX0 MIX1 MIX2")]
#[case::site_of_another_type(anchored("inst \"b\" MIX at MIX2 {\n}"), "MIX0 MIX1 MIX2 MIX3")]
#[case::wire_of_a_route(
    anchored("inst \"p\" PAD at PAD2 {\n}\nnet \"n\" {\nroute \"p\" Z -> TILE2 TWIN0 -> TAP\n}"),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::wire_of_a_pip(
    anchored(
        "inst \"p\" PAD at PAD2 {\n}\nnet \"n\" {\noutpin \"p\" Z\npip TILE2 PAD_OUT -> TWIN0\npip TILE2 TWIN0 -> TAP\n}"
    ),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::wire_after_a_gap(
    anchored("net \"n\" {\nroute \"a\" O ~> TILE2 TAP\n}"),
    "MIX1 MIX2 MIX3"
)]
#[case::wire_that_tiles_of_two_types_have(
    anchored("net \"n\" port \"p\" at TILE2 MEET {\noutpin \"a\" O\n}"),
    "MIX1 MIX2 MIX3 MIX4"
)]
#[case::wire_of_a_port(
    anchored("net \"n\" port \"p\" at TILE2 TAP {\noutpin \"a\" O\n}"),
    "MIX1 MIX2 MIX3"
)]
#[case::site_of_a_through_step(
    anchored(
        "inst \"p\" PAD at PAD2 {\n}\nnet \"n\" {\nroute \"p\" Z -> TILE2 TWIN0 -> TAP -> through MIX2 I O\n}"
    ),
    "MIX0 MIX1 MIX2 MIX3"
)]
#[case::tile_before_the_anchor(
    anchored("inst \"p\" PAD at PAD1 {\n}\nnet \"n\" {\nroute \"p\" Z -> TILE1 TWIN0 -> TAP\n}").replace("MIX1", "MIX2"),
    "MIX2 MIX3 MIX4"
)]
#[case::route_whose_wire_leads_elsewhere(
    anchored(
        "inst \"b\" MIX at MIX2 {\n}\nnet \"n\" {\nroute \"a\" O -> TILE1 TAP_OUT -> \"b\" I1\n}"
    ),
    "MIX1"
)]
#[case::route_whose_wire_leads_to_the_next_tile(
    anchored(
        "inst \"p\" PAD at PAD1 {\n}\ninst \"b\" MIX at MIX2 {\n}\n\
              net \"n\" {\nroute \"p\" Z -> TILE1 TWIN0 -> MEET -> \"b\" I0\n}"
    ),
    "MIX1 MIX2 MIX3"
)]
#[case::route_after_a_gap(
    anchored(
        "inst \"b\" MIX at MIX2 {\n}\nnet \"n\" {\nroute \"a\" O ~> TILE1 TWIN0 -> MEET -> \"b\" I0\n}"
    ),
    "MIX1 MIX2 MIX3"
)]
#[case::open_chain_in_the_macro(open_chain(), "MIX2 MIX3")]
#[case::site_of_a_nested_copy(around("", "MIX2"), "PAD1 PAD2 PAD3")]
#[case::wire_of_a_port_of_a_nested_copy(
    around("net \"n\" port \"p\" at TILE2 TAP {\noutpin \"a\" O\n}", "MIX1"),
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
    anchored("net \"n\" {\npip TILE1 TYPO -> TAP\n}"),
    "line 7: tile TILE1 has no wire 'TYPO'",
    "unknown-wire"
)]
#[case::site_of_another_type_than_the_text_says(
    anchored("inst \"b\" MIX at PAD1 {\n}"),
    "line 6: site PAD1 is a PAD, not a MIX",
    "wrong-site-type"
)]
#[case::route_without_a_path(
    anchored("net \"n\" {\nroute \"a\" O -> TILE1 TWIN0\n}"),
    "line 7: no PIP leads from TILE1 TAP_OUT to TILE1 TWIN0. Write the steps to one of the PIPs that drive TILE1 TWIN0: TILE1 PAD_OUT -> TWIN0",
    "no-pip-for-step"
)]
#[case::nested_copy_that_does_not_fit(
    around("inst \"b\" PAD at PAD3 {\n}", "MIX4"),
    "line 6 (via place \"m/c\" on line 12): site PAD3 of copy 'm/c' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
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
    CELL.replace("\"cell\"", "\"m\""),
    "MIX3",
    "MIX3 PAD3",
    &["TILE3 PAD_OUT -> TWIN0", "TILE3 TWIN0 -> MEET"]
)]
#[case::path_through_a_site(
    "macro \"m\" anchor \"p\" {\ninst \"p\" PAD at PAD1 {\n}\nnet \"n\" {\n\
     route \"p\" Z -> TILE1 TWIN0 -> TAP -> through MIX1 I O\n}\n}\n".to_owned(),
    "PAD2",
    "PAD2 MIX2",
    &["TILE2 PAD_OUT -> TWIN0", "TILE2 TWIN0 -> TAP", "TILE2 TAP -> TAP_OUT"]
)]
#[case::nested_copy(
    around("net \"n\" {\npip TILE1 PAD_OUT -> TWIN0\nroute \"b\" Z -> TILE1 TWIN0 -> MEET\n}\n\
            inst \"b\" PAD at PAD1 {\n}", "MIX2"),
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
#[case::output_pin("net \"n\" port \"p\" at \"a\" O {\n}", "p TAP_OUT out")]
#[case::input_pin("net \"n\" port \"p\" at \"a\" I0 {\n}", "p MIX_I0 in")]
#[case::input_pin_that_the_macro_drives(
    "inst \"b\" PAD at PAD1 {\n}\nnet \"n\" port \"p\" at \"b\" D {\nroute \"b\" Z -> TILE1 TWIN0 -> \"b\" D\n}",
    "p MEET out"
)]
#[case::wire_that_the_macro_drives(
    "net \"n\" port \"p\" at TILE1 TAP_OUT {\nroute \"a\" O -> TILE1 TAP_OUT\n}",
    "p TAP_OUT out"
)]
#[case::wire_of_a_constant_net("net \"n\" gnd port \"p\" at TILE1 TWIN0 {\n}", "p TWIN0 out")]
#[case::wire_that_a_net_outside_drives(
    "net \"n\" port \"p\" at TILE1 TWIN0 {\nroute TILE1 TWIN0 -> MEET\n}",
    "p TWIN0 in"
)]
#[case::order_of_the_text(
    "net \"z\" port \"z\" at \"a\" I1 {\n}\nnet \"b\" port \"b\" at \"a\" O {\n}",
    "z MIX_I1 in, b TAP_OUT out"
)]
#[case::ports_of_a_nested_copy(
    "place \"cell\" as \"c\" at MIX2\n\
     net \"i\" port \"i\" at TILE2 MIX_I1 {\nroute TILE2 MIX_I1 -> port \"c\" \"en\"\n}\n\
     net \"j\" port \"j\" at TILE2 MIX_I0 {\nroute TILE2 MIX_I0 -> port \"c\" \"ci\"\n}\n\
     net \"o\" port \"o\" at TILE2 MEET {\nroute port \"c\" \"co\" -> TILE2 MEET\n}",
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
    let tile = match parts.contains("place") {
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
    "inst \"b\" PAD at PAD2 {\n}",
    "MIX4",
    "line 6: site PAD2 of copy 'm' moves to tile LAST, which has no such site. Choose another site for the copy",
    "moved-site-missing"
)]
#[case::fault_of_a_part(
    "net \"n\" {\nroute \"a\" O -> TILE1 TWIN0\n}",
    "MIX2",
    "line 7: no PIP leads from TILE2 TAP_OUT to TILE2 TWIN0. Write the steps to one of the PIPs that drive TILE2 TWIN0: TILE2 PAD_OUT -> TWIN0",
    "no-pip-for-step"
)]
#[case::open_route(
    "net \"n\" {\nroute \"a\" O ~> TILE1 TWIN0\n}",
    "MIX2",
    "line 7: the route from \"m/a\" O to TILE2 TWIN0 is open. Run `route` to fill it, or write its steps",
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
