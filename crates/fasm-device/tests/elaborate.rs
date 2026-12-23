use fasm::{
    Design, Header, Item, Macro, MacroItem, Net, NetStatementKind, Port, Version, load_design,
};
use fasm_device::{DesignError, RouteOptions, compile, elaborate, occupy, route, upgrade};
use rstest::rstest;
use std::borrow::Cow;
use std::fs;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, anchored, codes};

const SOURCE: &str = "inst src = MIX(MIX1) {\n}\ninst in = PAD(PAD1) {\n}\n";

/// A net to `ci` of a copy in the second inner tile, and one to `en` of every copy.
fn inputs(first: &str, all: &str) -> String {
    format!(
        "net carry {{\n  in.Z -> TILE1/TWIN0 -> MEET -> {first}.ci\n}}\n\
         net on {{\n  src.O -> TILE1/TAP_OUT -> {all}.en\n}}\n"
    )
}

fn ports_of(source: &Macro) -> impl Iterator<Item = &Port> {
    source.items.iter().filter_map(|item| match item {
        MacroItem::Net(net) => net.port.as_ref(),
        _ => None,
    })
}

impl Names {
    /// The parts of the design that `items` stands for. They read back as the same design.
    fn elaborated(&self, items: &str) -> String {
        let design = self.design(items);
        let flat = elaborate(&design, &self.device())
            .unwrap_or_else(|error| panic!("{error}"))
            .into_owned();
        assert_eq!(fasm::parse_design(&flat.to_string()).unwrap(), flat);
        assert!(
            !flat
                .items
                .iter()
                .any(|item| matches!(item, Item::Macro(_) | Item::Chain(_) | Item::Import(_)))
        );
        flat.to_string()
    }

    /// `items` stands for `parts`, and compiles to the same features.
    fn assert_parts(&self, items: &str, parts: &str) {
        assert_eq!(self.elaborated(items), self.design(parts).to_string());
        assert_eq!(self.features(items), self.features(parts));
    }

    fn features(&self, items: &str) -> String {
        let lines = compile(&self.design(items), &self.device());
        fasm::to_canonical_text(lines.unwrap_or_else(|error| panic!("{error}")))
    }

    fn assert_fault(&self, items: &str, faults: &str, expected: &[&str]) {
        let error = elaborate(&self.design(items), &self.device()).unwrap_err();
        assert_eq!(
            (error.to_string(), codes(&error)),
            (self.fill(faults), expected.to_vec())
        );
        self.assert_every_command_fails(&self.design(items), &error);
    }

    fn assert_every_command_fails(&self, design: &Design, error: &DesignError) {
        let device = self.device();
        assert_eq!(&compile(design, &device).unwrap_err(), error);
        let found = occupy(design, &device).err();
        if codes(error) == ["open-chain"] {
            assert!(found.is_none_or(|found| !codes(&found).contains(&"open-chain")));
        } else {
            assert_eq!(found.as_ref(), Some(error));
        }
    }

    /// The faults that only `compile` finds, because they are in the parts themselves.
    fn assert_part_fault(&self, items: &str, faults: &str, expected: &[&str]) {
        let design = self.design(items);
        elaborate(&design, &self.device()).unwrap_or_else(|error| panic!("{error}"));
        let error = compile(&design, &self.device()).unwrap_err();
        assert_eq!(
            (error.to_string(), codes(&error)),
            (self.fill(faults), expected.to_vec())
        );
    }
}

#[rstest]
#[case::no_items("")]
#[case::no_macros("inst mix = MIX(MIX1) {\n}\nnet n {\n}\n")]
#[case::reservation("reserve MIX1\n")]
fn design_without_the_new_items_passes_through(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
) {
    let design = fabric.design(items);
    let flat = elaborate(&design, &fabric.device()).unwrap();
    assert!(matches!(flat, Cow::Borrowed(same) if std::ptr::eq(same, &design)));
}

/// The parts of `CELL` as `copy`, in the inner tile with the number `tile`.
fn cell_parts(copy: &str, tile: u32, co: &str) -> String {
    format!(
        "inst {copy}/mix = MIX(MIX{tile}) {{\n  CLOCK: RISING\n}}\n\
         inst {copy}/pad = PAD(PAD{tile}) {{\n}}\n\
         net {copy}/co {{\n  {copy}/pad.Z -> TILE{tile}/TWIN0 -> MEET\n{co}}}\n"
    )
}

#[rstest]
#[case::where_it_is_written(1)]
#[case::one_tile_on(2)]
#[case::three_tiles_on(4)]
fn copy_has_the_parts_of_its_macro(#[values(COLUMN, ROW)] fabric: Names, #[case] tile: u32) {
    let source = CELL.replace("port ci = mix.I0", "net ci");
    let source = source.replace("port en = mix.I1", "net en");
    let items = format!("{source}inst u = cell(MIX{tile})\n");
    let parts = format!(
        "inst u/mix = MIX(MIX{tile}) {{\n  CLOCK: RISING\n}}\n\
         inst u/pad = PAD(PAD{tile}) {{\n}}\n\
         net u/ci {{\n}}\nnet u/en {{\n}}\n\
         net u/co {{\n  u/pad.Z -> TILE{tile}/TWIN0 -> MEET\n}}\n"
    );
    assert_eq!(fabric.elaborated(&items), fabric.design(&parts).to_string());
    let used = parts.replace("net u/ci {\n}\nnet u/en {\n}\n", "");
    let items = items.replace("  net ci {\n  }\n  net en {\n  }\n", "");
    fabric.assert_parts(&items, &used);
}

#[rstest]
fn pin_of_a_net_without_a_path_stays(#[values(COLUMN, ROW)] fabric: Names) {
    let net =
        |name: &str, pad: &str| format!("net {name} {{\n  outpin {pad}.Z\n  inpin {pad}.D\n}}\n");
    let pads = "inst b = PAD(PAD1) {\n}\n";
    let source = anchored(&format!("{pads}{}", net("n", "b")));
    let flat = fabric.elaborated(&format!("{source}inst u = m(MIX2)\n"));
    let copy = "inst u/a = MIX(MIX2) {\n}\ninst u/b = PAD(PAD2) {\n}\n";
    let expected = fabric.design(&format!("{copy}{}", net("u/n", "u/b")));
    assert_eq!(flat, expected.to_string());
}

#[rstest]
fn chain_joins_each_copy_to_the_next(#[values(COLUMN, ROW)] fabric: Names) {
    let place = "inst u = cell([MIX2, MIX3, MIX4])\n";
    let chain = "chain u.co -> u.ci\n";
    let items = [CELL, SOURCE, place, &inputs("u[0]", "u[*]"), chain].concat();
    let parts = [
        SOURCE,
        &cell_parts("u[0]", 2, "  TILE2/MEET -> u[1]/mix.I0\n"),
        &cell_parts("u[1]", 3, "  TILE3/MEET -> u[2]/mix.I0\n"),
        &cell_parts("u[2]", 4, ""),
        "net carry {\n  in.Z -> TILE1/TWIN0 -> MEET -> u[0]/mix.I0\n}\n\
         net on {\n  src.O -> TILE1/TAP_OUT -> u[0]/mix.I1\n  \
         TILE1/TAP_OUT -> u[1]/mix.I1\n  TILE1/TAP_OUT -> u[2]/mix.I1\n}\n",
    ];
    fabric.assert_parts(&items, &parts.concat());
}

/// A macro with ports at an output pin, an input pin and a wire.
const PINS: &str = "\
macro pins<mix> {
  inst mix = MIX(MIX1) {
  }
  inst pad = PAD(PAD1) {
  }
  port z = pad.Z {
  }
  port i = mix.I0 {
  }
  port w = TILE1/TAP_OUT {
    mix.O -> TILE1/TAP_OUT
  }
}
";

const IN: &str = "inst in = PAD(PAD1) {\n}\n";
const PINS_PARTS: &str = "inst u/mix = MIX(MIX2) {\n}\ninst u/pad = PAD(PAD2) {\n}\n";
const IN_TO_PIN: &str = "net m {\nin.Z -> TILE1/TWIN0 -> MEET -> u/mix.I0\n}\n";
const UNUSED_Z: &str = "net u/z {\noutpin u/pad.Z\n}\n";
const UNUSED_W: &str = "net u/w {\nu/mix.O -> TILE2/TAP_OUT\n}\n";

#[rstest]
#[case::unused_outputs(String::new(), [UNUSED_Z, UNUSED_W, IN_TO_PIN].concat())]
#[case::output_pin_starts_a_route(
    "net n {\nu.z -> TILE2/TWIN0 -> MEET\n}".to_owned(),
    [UNUSED_W, IN_TO_PIN, "net n {\nu/pad.Z -> TILE2/TWIN0 -> MEET\n}"].concat()
)]
#[case::the_net_may_name_the_output_pin(
    "net n {\noutpin u/pad.Z\nu.z -> TILE2/TAP\n}".to_owned(),
    [
        UNUSED_W,
        IN_TO_PIN,
        "net n {\noutpin u/pad.Z\nu/pad.Z -> TILE2/TAP\n}",
    ].concat()
)]
#[case::output_wire_starts_a_route(
    "net n {\nu.w -> TILE2/TAP_OUT\n}".to_owned(),
    [
        UNUSED_Z,
        IN_TO_PIN,
        "net n {\nTILE2/TAP_OUT -> TAP_OUT\nu/mix.O -> TILE2/TAP_OUT\n}",
    ].concat()
)]
fn port_becomes_its_pin_or_its_wire(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] nets: String,
    #[case] flat_nets: String,
) {
    let place = "inst u = pins(MIX2)\n";
    let drive = IN_TO_PIN.replace("u/mix.I0", "u.i");
    let items = [PINS, IN, place, &drive, &nets].concat();
    let parts = [IN, PINS_PARTS, &flat_nets].concat();
    fabric.assert_parts(&items, &parts);
}

#[rstest]
fn input_port_starts_a_branch_at_its_wire(#[values(COLUMN, ROW)] fabric: Names) {
    let nets = "net m {\nin.Z -> TILE1/TWIN0 -> MEET -> u.i\n\
                u.i -> TILE1/MEET\n}\n";
    let flat = fabric.elaborated(&[PINS, IN, "inst u = pins(MIX2)\n", nets].concat());
    let branch = "\n  TILE2/MIX_I0 -> TILE1/MEET\n}";
    assert!(flat.contains(&fabric.fill(branch)), "{flat}");
}

#[rstest]
#[case::constant_net("net n {\n1'b0 -> u.i\n}", "net n {\n1'b0 -> u/a.I0\n}")]
#[case::constant_in_the_macro_and_outside(
    "net n = 1'b0 {\nu.tie -> u.i\n}",
    "net n = 1'b0 {\nTILE2/TWIN0 -> u/a.I0\n1'b0 -> TILE2/TWIN0\n}"
)]
#[case::constant_in_the_macro(
    "net n {\nu.tie -> u.i\n}",
    "net n {\nTILE2/TWIN0 -> u/a.I0\n1'b0 -> TILE2/TWIN0\n}"
)]
fn joined_net_takes_the_constant(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] net: &str,
    #[case] flat_net: &str,
) {
    let source = anchored(
        "port i = a.I0 {\n}\n\
         port tie = TILE1/TWIN0 {\n1'b0 -> TILE1/TWIN0\n}",
    );
    let items = [&source, "inst u = m(MIX2)\n", net].concat();
    let flat = fabric.elaborated(&items);
    let expected = fabric.design(flat_net).to_string();
    let (_, expected) = expected.split_once("\nnet").unwrap();
    assert!(flat.ends_with(expected), "{flat}");
}

/// A macro with its own `PAD`, and a cell in the next tile that takes its input from it.
const PAIR: &str = "\
macro pair<hub> {
  inst hub = PAD(PAD1) {
  }
  inst c = cell(MIX2)
  net link {
    hub.Z -> TILE1/TWIN0 -> MEET -> c.ci
  }
  port in = TILE2/MIX_I1 {
    TILE2/MIX_I1 -> c.en
  }
  port out = TILE2/MEET {
    c.co -> TILE2/MEET
  }
}
";

#[rstest]
fn nested_copy_moves_with_the_macro_around_it(#[values(COLUMN, ROW)] fabric: Names) {
    let items = [
        CELL,
        PAIR,
        SOURCE,
        "inst p = pair(PAD3)\n",
        "net on {\nsrc.O -> TILE1/TAP_OUT -> p.in\n}\n",
    ];
    let parts = [
        SOURCE,
        "inst p/hub = PAD(PAD3) {\n}\n\
         inst p/c/mix = MIX(MIX4) {\nCLOCK: RISING\n}\n\
         inst p/c/pad = PAD(PAD4) {\n}\n\
         net p/link {\np/hub.Z -> TILE3/TWIN0 -> MEET -> p/c/mix.I0\n}\n\
         net p/out {\nTILE4/MEET -> MEET\n\
         p/c/pad.Z -> TILE4/TWIN0 -> MEET\n}\n\
         net on {\nsrc.O -> TILE1/TAP_OUT -> TILE4/MIX_I1\n\
         TILE4/MIX_I1 -> p/c/mix.I1\n}\n",
    ];
    fabric.assert_parts(&items.concat(), &parts.concat());
}

#[rstest]
fn net_outside_joins_a_chain_that_is_not_on_one_node(#[values(COLUMN, ROW)] fabric: Names) {
    let nets = "net n {\nu[0].z -> TILE2/TWIN0 -> MEET -> u[1].i\n}\n\
                net m {\nin.Z -> TILE1/TWIN0 -> MEET -> u[0].i\n}\n";
    let place = "inst u = pins([MIX2, MIX3])\n";
    let open = [PINS, IN, place, nets].concat();
    let joined = open.clone() + "chain u.z -> u.i\n";
    assert_eq!(fabric.elaborated(&joined), fabric.elaborated(&open));
    assert_eq!(fabric.features(&joined), fabric.features(&open));
}

/// A macro with an output pin `z` in one tile and the wire `w` that it always drives in another.
fn always(pin_tile: u32, wire_tile: u32) -> String {
    anchored(&format!(
        "inst p = PAD(PAD{pin_tile}) {{\n}}\n\
         port z = p.Z {{\n}}\n\
         port w = TILE{wire_tile}/TWIN0 {{\nTILE{wire_tile}/TWIN0 -> MEET\n}}"
    ))
}

#[rstest]
#[case::from_the_pin(always(2, 1), "PAD1", "u[0].w", "u.z -> u.w", "MIX1, MIX2, MIX3", [2, 3])]
#[case::to_the_pin(always(1, 2), "PAD4", "u[2].w", "u.w -> u.z", "MIX1, MIX2, MIX3", [2, 3])]
fn chain_joins_ports_that_pips_without_bits_join(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] source: String,
    #[case] driver: &str,
    #[case] open: &str,
    #[case] chain: &str,
    #[case] sites: &str,
    #[case] tiles: [u32; 2],
) {
    let items = format!(
        "{source}inst u = m([{sites}])\ninst in = PAD({driver}) {{\n}}\n\
         net n {{\nin.Z -> {open}\n}}\n"
    );
    let joined = fabric.features(&format!("{items}chain {chain}\n"));
    let flat = fabric.elaborated(&format!("{items}chain {chain}\n"));
    for tile in tiles {
        assert!(joined.contains(&fabric.fill(&format!("TILE{tile}.TWIN0>MEET"))));
        let route = format!(".Z -> TILE{tile}/TWIN0\n");
        assert!(flat.contains(&fabric.fill(&route)), "{flat}");
    }
}

#[rstest]
fn chain_joins_a_slice_of_ports(#[values(COLUMN, ROW)] fabric: Names) {
    let bits = anchored(
        "inst p = PAD(PAD1) {\n}\n\
         port o[1] = TILE1/MEET as o1 {\np.Z -> TILE1/TWIN0 -> MEET\n}\n\
         port o[0] = TILE1/TAP_OUT as o0 {\na.O -> TILE1/TAP_OUT\n}\n\
         port i[1] = a.I1 as i1 {\n}\n\
         port i[0] = a.I0 as i0 {\n}",
    );
    let place = "inst u = m([MIX1, MIX2])\n\
                 net z {\n1'b0 -> u[0].i[0]\n1'b0 -> u[0].i[1]\n}\n";
    let flat = fabric.elaborated(&[&bits, place, "chain u.o[1:0] -> u.i[0:1]\n"].concat());
    for joined in [
        "  TILE1/MEET -> u[1]/a.I0\n",
        "  TILE1/TAP_OUT -> u[1]/a.I1\n",
    ] {
        assert!(flat.contains(&fabric.fill(joined)), "{flat}");
    }
}

#[rstest]
fn gap_in_a_macro_moves_but_does_not_compile(#[values(COLUMN, ROW)] fabric: Names) {
    let source = anchored("net n {\na.O ~> TILE1/TAP\n}");
    let items = source + "inst u = m(MIX2)\n";
    let flat = fabric.elaborated(&items);
    let gap = fabric.fill("\nnet u/n = u/a.O ~> TILE2/TAP\n");
    assert!(flat.contains(&gap), "{flat}");
    fabric.assert_part_fault(
        &items,
        "line 7 (via inst u on line 10): the path from u/a.O to TILE2/TAP is open. Run `route` to fill it, or write its steps",
        &["open-gap"],
    );
}

#[rstest]
fn macro_that_nothing_places_leaves_no_parts(#[values(COLUMN, ROW)] fabric: Names) {
    fabric.assert_parts(&[CELL, PAIR, SOURCE].concat(), SOURCE);
}

#[rstest]
#[case::direct(
    "macro m<a> {\ninst a = MIX(MIX1) {\n}\ninst u = m(MIX2)\n}",
    "line 6: macro 'm' places itself, as m -> m. Remove one of these `inst` statements"
)]
#[case::through_another(
    "macro m<a> {\ninst a = MIX(MIX1) {\n}\ninst u = n(MIX2)\n}\n\
     macro n<a> {\ninst a = MIX(MIX1) {\n}\ninst u = m(MIX2)\n}",
    "line 11: macro 'm' places itself, as m -> n -> m. Remove one of these `inst` statements"
)]
fn macro_that_places_itself(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
) {
    fabric.assert_fault(items, fault, &["macro-cycle"]);
}

#[rstest]
#[case::macro_twice(
    anchored("") + &anchored(""),
    "line 8: macro 'm' is there twice. The other one is on line 3. Rename one of them",
    "declared-twice"
)]
#[case::copy_twice(
    anchored("") + "inst u = m(MIX1)\ninst u = m(MIX2)",
    "line 9: copy 'u' is there twice. The other one is on line 8. Rename one of them",
    "declared-twice"
)]
#[case::port_twice(
    anchored("port p = a.I0 as x {\n}\nport p = a.I1 as y {\n}"),
    "line 8: port 'p' is there twice. The other one is on line 6. Rename one of them",
    "declared-twice"
)]
#[case::unknown_kind(
    anchored("") + "inst u = n(MIX1)",
    "line 8: 'n' is neither a site type of the device nor a macro. The macros are m",
    "unknown-kind"
)]
#[case::no_macros(
    "inst u = n(MIX1)".to_owned(),
    "line 3: 'n' is neither a site type of the device nor a macro. There are no macros",
    "unknown-kind"
)]
#[case::array_without_its_index(
    anchored("") + "inst u = m([MIX1, MIX2])\nnet n {\nu.p -> TILE1/TAP\n}",
    "line 10: no copy is called 'u'. The copies are u[0] to u[1]",
    "unknown-copy"
)]
#[case::unknown_array(anchored("") + "chain u.a -> u.b", "line 8: no copy is called 'u'. There are no copies", "unknown-copy")]
#[case::unknown_port(
    anchored("port p = a.O as x {\n}") + "inst u = m(MIX1)\nnet n {\nu.q -> TILE1/TAP\n}",
    "line 11: copy 'u' has no port 'q'. The ports are p",
    "unknown-port"
)]
#[case::no_ports(
    anchored("") + "inst u = m(MIX1)\nnet n {\nu.q -> TILE1/TAP\n}",
    "line 10: copy 'u' has no port 'q'. There are no ports",
    "unknown-port"
)]
#[case::unknown_anchor(anchored("").replace("m<a>", "m<b>"), "line 3: the anchor 'b' of macro 'm' is not one of its instances. The instances are a", "unknown-anchor")]
#[case::port_at_an_unknown_instance(
    anchored("port p = b.O as x {\n}"),
    "line 6: no instance is called 'b'",
    "unknown-instance"
)]
#[case::port_at_an_unknown_pin(
    anchored("port p = a.Q as x {\n}"),
    "line 6: site MIX1 has no routable pin 'Q'",
    "unknown-pin"
)]
fn names_that_do_not_fit(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: String,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    fabric.assert_fault(&items, fault, &[code]);
}

#[rstest]
#[case::site_outside_the_grid(
    anchored("inst b = PAD(PAD3) {\n}"),
    "MIX2, MIX4",
    "line 6 (via inst u[1] on line 9): site PAD3 of copy 'u[1]' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
    "outside-grid"
)]
#[case::wire_outside_the_grid(
    anchored("net n {\npip TILE3/TWIN0 -> TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via inst u[1] on line 10): tile TILE3 of copy 'u[1]' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
    "outside-grid"
)]
#[case::site_of_another_type(
    anchored("inst b = MIX(MIX2) {\n}"),
    "MIX2, MIX4",
    "line 6 (via inst u[1] on line 9): site MIX2 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::site_that_is_not_there(
    anchored("inst b = PAD(PAD2) {\n}"),
    "MIX2, MIX4",
    "line 6 (via inst u[1] on line 9): site PAD2 of copy 'u[1]' moves to tile LAST, which has no such site. Choose another site for the copy",
    "moved-site-missing"
)]
#[case::wire_that_is_not_there(
    anchored("net n {\nTILE1/TWIN0 -> TILE2/TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via inst u[1] on line 10): wire TILE2/TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::wire_of_a_pip(
    anchored("net n {\npip TILE2/TWIN0 -> TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via inst u[1] on line 10): wire TILE2/TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::wire_of_a_port(
    anchored("port p = TILE2/TAP as n {\noutpin a.O\n}"),
    "MIX2, MIX4",
    "line 6 (via inst u[1] on line 10): wire TILE2/TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::site_of_a_through_step(
    anchored("net n {\nTILE2/TWIN0 -> TILE1/TWIN0 -> MIX2(I -> O)\n}"),
    "MIX2, MIX4",
    "line 7 (via inst u[1] on line 10): site MIX2 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::anchor_at_another_index(
    anchored(""),
    "MIX2, PAD2",
    "line 8: the anchor MIX1 of copy 'u[1]' cannot move to PAD2, which has another place in its tile. Choose MIX2",
    "anchor-site"
)]
#[case::anchor_with_no_site_in_the_tile(
    anchored("").replace("MIX(MIX1)", "PAD(PAD1)"), "PAD2, LAST_SITE", "line 8: the anchor PAD1 of copy 'u[1]' cannot move to LAST_SITE, which has another place in its tile. Choose a site in another tile", "anchor-site"
)]
#[case::anchor_at_another_type(
    anchored(""),
    "MIX2, LAST_SITE",
    "line 8: site MIX1 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::site_of_another_type_than_the_text_says(
    anchored("inst b = MIX(PAD1) {\n}"),
    "MIX2",
    "line 6 (via inst u on line 9): site PAD2 is a PAD, not a MIX",
    "wrong-site-type"
)]
#[case::anchor_at_an_unknown_site(
    anchored(""),
    "MIX2, TYPO",
    "line 8: the device has no site 'TYPO'",
    "unknown-site"
)]
fn places_that_do_not_fit(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] source: String,
    #[case] sites: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let place = if sites.contains(',') {
        format!("[{sites}]")
    } else {
        sites.to_owned()
    };
    let items = format!("{source}inst u = m({place})\n");
    fabric.assert_fault(&items, fault, &[code]);
}

#[rstest]
#[case::nets_of_a_chain(
    [CELL, "inst u = cell([MIX2, MIX3])\nnet g {\n\
      1'b0 -> u[*].en\n1'b0 -> u[0].ci\n}\n\
      net a {\nu[0].co -> TILE2/TWIN1\n}\n\
      net b {\n1'b0 -> u[1].ci\n}\n\
      chain u.co -> u.ci"].concat(),
    "line 28: port 'ci' of copy 'u[1]' is in net 'a' and in net 'b'. Join it in one of them",
    "port-in-two-nets"
)]
#[case::open_chain_with_an_input_that_nothing_else_reaches(
    [PINS, IN, "inst u = pins([MIX2, MIX3])\n", "net m {\n\
      in.Z -> TILE1/TWIN0 -> MEET -> u[0].i\n}\nchain u.z -> u.i"].concat(),
    "line 22: neither a net nor PIPs without bits join `u[0].z` and `u[1].i`. Run `route` to add a net, or write one",
    "open-chain"
)]
#[case::two_constants(
    anchored("port t = TILE1/TAP 1'b0 {\n}")
        + "inst u = m(MIX2)\nnet n = 1'b1 {\nu.t -> TILE2/TAP_OUT\n}",
    "line 11: net 'n' is both `1'b0` and `1'b1`. Make two nets of it",
    "two-constants"
)]
fn nets_that_do_not_join(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: String,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    fabric.assert_fault(&items, fault, &[code]);
}

const PORTS: &str = "\
macro m<a> {
inst a = MIX(MIX1) {
}
port i = a.I0 {
}
port o = a.O {
}
}
inst u = m([MIX2, MIX3])
net g {
1'b0 -> u[*].i
}
";

#[rstest]
#[case::two_nets(
    "net n {\n1'b0 -> u[0].i\n}",
    "line 16: port 'i' of copy 'u[0]' is in net 'n' and in net 'g'. Join it in one of them",
    "port-in-two-nets"
)]
#[case::open_chain(
    "chain u.o -> u.o",
    "line 15: neither a net nor PIPs without bits join `u[0].o` and `u[1].o`. Run `route` to add a net, or write one",
    "open-chain"
)]
#[case::chain_of_one_copy(
    "inst v = m(MIX1)\nnet n {\n1'b0 -> v.i\n}\nchain v.o -> v.i",
    "line 19: `chain` joins each copy to the next one, but 'v' is one copy. Remove the line",
    "short-chain"
)]
fn ports_that_do_not_join(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    fabric.assert_fault(&[PORTS, items].concat(), fault, &[code]);
}

#[rstest]
#[case::port_outside_a_macro(
    "net n {\n}",
    "line 15: net 'n' has the port 'i', but only a net in a macro can have one",
    "port-outside-macro"
)]
#[case::uneven_chain(
    "chain u.o -> u.i",
    "line 15: `chain` joins 1 ports to 3. Give both sides the same number",
    "uneven-chain"
)]
#[case::ends_before_the_last_step(
    "net n {\nTILE2/TAP -> u[*].i\n}",
    "line 16: `u[*].i` has several ends, so it can only be the last step of a path. Name one of \
     them",
    "ends-inside-path"
)]
fn item_that_no_text_can_state(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let mut design = fabric.design(&[PORTS, items].concat());
    let [Item::Macro(source), .., last] = design.items.as_mut_slice() else {
        panic!("{design}")
    };
    match last {
        Item::Net(Net { statements, .. }) if !statements.is_empty() => {
            let Some(NetStatementKind::Route(route)) = &mut statements[0].kind else {
                panic!("{design}")
            };
            route.hops.push(route.hops[0].clone());
        }
        Item::Net(net) => net.port = ports_of(source).next().cloned(),
        Item::Chain(chain) => chain.to.range = Some((0, 2)),
        _ => panic!("{design}"),
    }
    let error = elaborate(&design, &fabric.device()).unwrap_err();
    assert_eq!(
        (error.to_string().as_str(), codes(&error)),
        (fault, vec![code])
    );
    fabric.assert_every_command_fails(&design, &error);
}

#[rstest]
#[case::in_a_copy(
    "inst u = cell(MIX2)",
    "line 9 (via inst u on line 31): input port 'ci' of copy 'u' is not connected. End a path at it\n\
     line 11 (via inst u on line 31): input port 'en' of copy 'u' is not connected. End a path at it",
    &["unconnected-port"; 2]
)]
#[case::in_a_copy_in_a_copy(
    "inst p = pair(PAD2)",
    "line 24 (via inst p on line 31): input port 'in' of copy 'p' is not connected. End a path at it",
    &["unconnected-port"]
)]
fn input_port_that_nothing_reaches(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] place: &str,
    #[case] faults: &str,
    #[case] codes: &[&str],
) {
    fabric.assert_fault(&[CELL, PAIR, place].concat(), faults, codes);
}

const WRONG_SETTING: &str = "\
macro m<a> {
  inst a = MIX(MIX1) {
    TYPO: 1
  }
}
";

const SETTING_FAULT: &str = "has no setting 'TYPO'. Its settings are CLOCK, TABLE, LEVEL";

#[rstest]
#[case::nothing_places_it("", format!("line 5: site MIX1 {SETTING_FAULT}"))]
#[case::each_copy_has_it(
    "inst u = m([MIX2, MIX3])",
    format!(
        "line 5 (via inst u[0] on line 8): site MIX2 {SETTING_FAULT}\n\
         line 5 (via inst u[1] on line 8): site MIX3 {SETTING_FAULT}"
    )
)]
#[case::copy_in_a_copy(
    "macro o<b> {\ninst b = PAD(PAD1) {\n}\ninst v = m(MIX2)\n}\n\
     inst u = o(PAD3)",
    format!("line 5 (via inst u/v on line 11, inst u on line 13): site MIX4 {SETTING_FAULT}")
)]
fn fault_of_a_part_names_its_copy(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] faults: String,
) {
    let codes = vec!["unknown-setting"; faults.lines().count()];
    fabric.assert_part_fault(&[WRONG_SETTING, items].concat(), &faults, &codes);
}

#[rstest]
#[case::two_copies(
    "inst u = m(MIX2)\ninst v = m(MIX2)",
    "line 4 (via inst v on line 9): site MIX2 already holds 'u/a'",
    "site-taken"
)]
#[case::copy_and_instance(
    "inst u = m(MIX2)\ninst b = MIX(MIX2) {\n}",
    "line 9: site MIX2 already holds 'u/a'",
    "site-taken"
)]
#[case::name_of_a_part(
    "inst u = m(MIX2)\ninst u/a = MIX(MIX3) {\n}",
    "line 9: instance 'u/a' is placed twice",
    "placed-twice"
)]
fn copies_that_overlap(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let source = anchored("").replace("}\n}", "CLOCK: RISING\n}\n}");
    fabric.assert_part_fault(&[&source, items].concat(), fault, &[code]);
}

#[rstest]
#[case::instance_that_is_not_there(
    "",
    "net n {\nw.p -> TILE1/TAP\n}",
    "line 10: no instance is called 'w'",
    &["unknown-instance"]
)]
#[case::two_constants(
    "port t = TILE1/TWIN0 {\n1'b0 -> TILE1/TWIN0\n}",
    "net n = 1'b1 {\nu.t -> TILE2/TAP_OUT\n}",
    "line 11: net 'n' is both `1'b0` and `1'b1`. Make two nets of it",
    &["two-constants"]
)]
fn fault_that_only_the_parts_show(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] port: &str,
    #[case] net: &str,
    #[case] fault: &str,
    #[case] codes: &[&str],
) {
    let items = [&anchored(port), "inst u = m(MIX2)\n", net].concat();
    fabric.assert_part_fault(&items, fault, codes);
}

/// Checks the macros of `library.fasmpp`, which the main file calls `lib/m`.
#[rstest]
#[case::fault_of_a_part(
    "PART",
    "TYPO: 1",
    "inst u = lib/m(MIX2)",
    format!("line 5 of DIR/library.fasmpp (via inst u on line 4): site MIX2 {SETTING_FAULT}"),
    "unknown-setting"
)]
#[case::fault_where_it_is_written(
    "PART",
    "TYPO: 1",
    "",
    format!("line 5 of DIR/library.fasmpp: site MIX1 {SETTING_FAULT}"),
    "unknown-setting"
)]
#[case::name_that_is_there_twice(
    "PART",
    "",
    "macro lib/m<a> {\ninst a = MIX(MIX1) {\n}\n}",
    "line 4: macro 'lib/m' is there twice. The other one is on line 3 of DIR/library.fasmpp. Rename one of them".to_owned(),
    "declared-twice"
)]
#[case::another_part(
    "elsewhere",
    "",
    "inst u = lib/m(MIX2)",
    "line 2 of DIR/library.fasmpp: the design targets elsewhere, but the device is PART".to_owned(),
    "wrong-part"
)]
fn fault_names_the_imported_file(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] part: &str,
    #[case] statement: &str,
    #[case] items: &str,
    #[case] fault: String,
    #[case] code: &'static str,
) {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, part: &str, items: &str| {
        let text = format!("fasmpp 2\ndesign d for \"{part}\"\n{items}\n");
        let path = folder.path().join(name);
        fs::write(&path, fabric.fill(&text)).unwrap();
        path
    };
    let source = format!("macro m<a> {{\ninst a = MIX(MIX1) {{\n{statement}\n}}\n}}");
    write("library.fasmpp", part, &source);
    let main = write(
        "top.fasmpp",
        "PART",
        &format!("import \"library.fasmpp\" as lib\n{items}"),
    );
    let design = load_design(&main).unwrap();
    let error = compile(&design, &fabric.device()).unwrap_err();
    let fault = fabric
        .fill(&fault)
        .replace("DIR", &folder.path().display().to_string());
    assert_eq!((error.to_string(), codes(&error)), (fault, vec![code]));
}

#[rstest]
fn import_that_is_not_read_is_a_fault(#[values(COLUMN, ROW)] fabric: Names) {
    fabric.assert_fault(
        "import \"lib.fasmpp\"\ninst u = m(MIX1)",
        "line 3: the file 'lib.fasmpp' is not read. Read the design with `load_design`",
        &["unread-import"],
    );
}

#[rstest]
fn import_alone_that_is_not_read_is_a_fault(#[values(COLUMN, ROW)] fabric: Names) {
    let design = fabric.design("import \"lib.fasmpp\"\n");
    let device = fabric.device();
    let errors = [
        route(&design, &device, &RouteOptions::default()).unwrap_err(),
        upgrade(&design, &device).unwrap_err(),
        elaborate(&design, &device).unwrap_err(),
    ];
    for error in errors {
        assert_eq!(codes(&error), ["unread-import"]);
    }
}

#[rstest]
fn every_new_item_needs_version_2(#[values(COLUMN, ROW)] fabric: Names) {
    let mut design = fabric.design(&[CELL, "inst u = cell([MIX2, MIX3])\n"].concat());
    design.header = Some(Header {
        version: Version::V1,
        ..design.header.unwrap()
    });
    let error = elaborate(&design, &fabric.device()).unwrap_err();
    let needed = "needs FASM++ 2. Give the design a header with that version";
    assert_eq!(
        (error.to_string(), codes(&error)),
        (
            format!("line 3: `macro` {needed}\nline 17: `inst NAME = MACRO([SITE])` {needed}"),
            vec!["needs-version-2"; 2]
        )
    );
    fabric.assert_every_command_fails(&design, &error);
}

#[rstest]
#[case::macros(CELL, &[(3, "macro")])]
#[case::array_and_chain(
    "inst u = m([MIX2, MIX3])\nchain u.a -> u.b",
    &[(3, "inst NAME = MACRO([SITE])"), (4, "chain")]
)]
fn upgrade_does_not_write_out_macros(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] refused: &[(u32, &str)],
) {
    let error = upgrade(&fabric.design(items), &fabric.device()).unwrap_err();
    let faults = refused.iter().map(|(line, statement)| {
        format!(
            "line {line}: `{statement}` has no place in an upgraded design. Run `elaborate` \
             first, which writes out what it stands for"
        )
    });
    assert_eq!(error.to_string(), faults.collect::<Vec<_>>().join("\n"));
    assert_eq!(codes(&error), vec!["needs-elaboration"; refused.len()]);
}

/// `u` is a copy of the empty macro `m`, or an array of them.
#[rstest]
#[case::one_step_ahead("inst u = m<AHEAD: 1>(MIX1)", "inst u = m(MIX2)")]
#[case::steps_ahead("inst u = m<AHEAD: 3>(MIX1)", "inst u = m(MIX4)")]
#[case::step_behind("inst u = m<BEHIND: 1>(MIX1)", "inst u = m(MIX0)")]
#[case::array_ahead("inst u = m<3, AHEAD: 1>(MIX1)", "inst u = m([MIX1, MIX2, MIX3])")]
#[case::array_behind(
    "inst u = m<4, BEHIND: 1>(MIX3)",
    "inst u = m([MIX3, MIX2, MIX1, MIX0])"
)]
#[case::array_with_gaps("inst u = m<2, AHEAD: 2>(MIX2)", "inst u = m([MIX2, MIX4])")]
#[case::array_of_one("inst u = m<1, ASIDE: 1>(MIX2)", "inst u = m([MIX2])")]
#[case::from_an_instance(
    "inst x = MIX(MIX1)\ninst u = m<AHEAD: 1>(x)",
    "inst x = MIX(MIX1)\ninst u = m(MIX2)"
)]
#[case::from_a_copy(
    "inst v = m(MIX1)\ninst u = m<2, AHEAD: 1>(v)",
    "inst v = m(MIX1)\ninst u = m([MIX1, MIX2])"
)]
#[case::from_a_copy_of_an_array(
    "inst v = m<2, AHEAD: 1>(MIX1)\ninst u = m<AHEAD: 1>(v[1])",
    "inst v = m([MIX1, MIX2])\ninst u = m(MIX3)"
)]
#[case::instance_named_as_its_site(
    "inst MIX1 = MIX(MIX1)\ninst u = m<AHEAD: 1>(MIX1)",
    "inst MIX1 = MIX(MIX1)\ninst u = m(MIX2)"
)]
#[case::site_type(
    "inst x = MIX(MIX1)\ninst u = MIX<AHEAD: 1>(x) {\n  CLOCK: RISING\n}",
    "inst x = MIX(MIX1)\ninst u = MIX(MIX2) {\n  CLOCK: RISING\n}"
)]
#[case::in_a_macro(
    "macro o<b> {\ninst b = MIX(MIX1)\ninst v = m<2, AHEAD: 1>(b)\n}\ninst u = o(MIX2)",
    "macro o<b> {\ninst b = MIX(MIX1)\ninst v = m([MIX1, MIX2])\n}\ninst u = o(MIX2)"
)]
fn steps_stand_for_sites(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] steps: &str,
    #[case] sites: &str,
) {
    let [steps, sites] = [steps, sites].map(|items| anchored("") + items);
    assert_eq!(fabric.elaborated(&steps), fabric.elaborated(&sites));
}

const NO_SITE: &str = "Choose another start or fewer steps";

#[rstest]
#[case::unknown_type(
    "inst u = n(MIX1)",
    "line 6: 'n' is neither a site type of the device nor a macro. The macros are m",
    "unknown-kind"
)]
#[case::unknown_start(
    "inst u = m<AHEAD: 1>(x)",
    "line 6: 'x' is neither a site nor an instance above this line. Correct the name, or move \
     this line below the instance",
    "unknown-start"
)]
#[case::start_below(
    "inst u = m<AHEAD: 1>(x)\ninst x = MIX(MIX1)",
    "line 6: 'x' is neither a site nor an instance above this line. Correct the name, or move \
     this line below the instance",
    "unknown-start"
)]
#[case::start_at_an_array(
    "inst x = m([MIX1, MIX2])\ninst u = m<AHEAD: 1>(x)",
    "line 7: 'x' is neither a site nor an instance above this line. Name one of its copies, x[0] \
     to x[1]",
    "unknown-start"
)]
#[case::start_outside_the_macro(
    "inst x = MIX(MIX1)\nmacro o<b> {\ninst b = MIX(MIX1)\ninst v = m<AHEAD: 1>(x)\n}",
    "line 9: 'x' is neither a site nor an instance above this line. Correct the name, or move \
     this line below the instance",
    "unknown-start"
)]
#[case::start_with_two_meanings(
    "inst MIX1 = MIX(MIX2)\ninst u = m<AHEAD: 1>(MIX1)",
    "line 7: 'MIX1' is a site and also an instance at site MIX2. Rename the instance, or write \
     the site where the steps start",
    "ambiguous-start"
)]
#[case::no_site_that_way(
    "inst u = m<ASIDE: 1>(MIX1)",
    "line 6: the steps ASIDE from MIX1 need a MIX at step 1, but the last one is at step 0. NO_SITE",
    "too-few-sites"
)]
#[case::steps_out_of_the_grid(
    "inst u = m<AHEAD: 4>(MIX1)",
    "line 6: the steps AHEAD from MIX1 need a MIX at step 4, but the last one is at step 3. NO_SITE",
    "too-few-sites"
)]
#[case::copies_out_of_the_grid(
    "inst u = m<9, AHEAD: 2>(MIX0)",
    "line 6: the steps AHEAD from MIX0 need a MIX at step 16, but the last one is at step 4. NO_SITE",
    "too-few-sites"
)]
#[case::list_of_a_site_type(
    "inst u = MIX([MIX1, MIX2])",
    "line 6: only a macro can have several copies, but MIX is a site type. Write one `inst` for \
     each site of 'u'",
    "array-of-sites"
)]
#[case::count_of_a_site_type(
    "inst u = MIX<2, AHEAD: 1>(MIX1)",
    "line 6: only a macro can have several copies, but MIX is a site type. Write one `inst` for \
     each site of 'u'",
    "array-of-sites"
)]
#[case::copy_with_a_body(
    "inst u = m(MIX1) {\n  CLOCK: RISING\n}",
    "line 6: 'u' is a copy of macro 'm', which has its own statements. Remove the block, or \
     change the macro",
    "copy-with-body"
)]
#[case::macro_named_as_a_site_type(
    "macro PAD {\ninst b = PAD(PAD1)\n}",
    "line 6: macro 'PAD' has the name of a site type of the device. Rename it",
    "macro-is-site-type"
)]
#[case::instance_and_copy_with_one_name(
    "inst u = m(MIX1)\ninst u = PAD(PAD2)",
    "line 7: instance 'u' is there twice. The other one is on line 6. Rename one of them",
    "declared-twice"
)]
#[case::outpin_at_a_port(
    "macro z {\ninst p = PAD(PAD1)\nport z = p.Z\n}\ninst u = z(PAD2)\nnet n {\n  outpin u.z\n}",
    "line 12: `u.z` is a port of a copy, not a pin of an instance. Write a path that has it",
    "port-as-pin"
)]
#[case::inpin_at_a_port(
    "macro z {\ninst p = PAD(PAD1)\nport z = p.Z\n}\ninst u = z(PAD2)\ninst x = PAD(PAD1)\n\
     net n {\n  outpin x.Z\n  inpin u.z\n}",
    "line 14: `u.z` is a port of a copy, not a pin of an instance. Write a path that has it",
    "port-as-pin"
)]
fn instances_that_do_not_fit(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let source = "macro m {\ninst a = MIX(MIX1)\n}\n";
    let items = [source, items].concat();
    fabric.assert_fault(&items, &fault.replace("NO_SITE", NO_SITE), &[code]);
}

/// A list of ends stands for one path to each of them.
#[rstest]
#[case::ports_and_pins(
    "in.Z -> TILE1/TWIN0 -> MEET ~> [u[0].i, u[1].i, x.I1]",
    &["in.Z -> TILE1/TWIN0 -> MEET ~> u[0].i", "TILE1/MEET ~> u[1].i", "TILE1/MEET ~> x.I1"]
)]
#[case::every_copy_in_a_list(
    "in.Z -> TILE1/TWIN0 -> MEET ~> [x.I1, u[*].i]",
    &["in.Z -> TILE1/TWIN0 -> MEET ~> x.I1", "TILE1/MEET ~> u[0].i", "TILE1/MEET ~> u[1].i"]
)]
#[case::every_copy_of_one("in.Z ~> [x.I1, v[*].i]", &["in.Z ~> x.I1", "in.Z ~> v.i"])]
fn list_of_ends_is_one_path_for_each(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] list: &str,
    #[case] paths: &[&str],
) {
    let around = |paths: &str| {
        let copies = "inst u = m([MIX2, MIX3])\ninst v = m(MIX4)\ninst x = MIX(MIX1)\n";
        let others = match paths.contains("v") {
            true => "net o {\n1'b0 ~> u[*].i\n}\n",
            false => "net o {\n1'b0 ~> v.i\n}\n",
        };
        let source = anchored("port i = a.I0");
        [&source, copies, IN, others, "net n {\n", paths, "\n}\n"].concat()
    };
    let expected = fabric.elaborated(&around(&paths.join("\n")));
    assert_eq!(fabric.elaborated(&around(list)), expected);
}

/// A port of a macro can be a port of a copy in it.
#[rstest]
fn port_at_a_port_of_a_copy(#[values(COLUMN, ROW)] fabric: Names) {
    let outer = "macro o<b> {\ninst b = PAD(PAD1)\ninst v = pins(MIX2)\n\
                 port z = v.z\nport i = v.i\nport w = v.w\n}\n";
    let direct = [PINS, IN, "inst u = pins(MIX3)\n"].concat();
    let nested = [PINS, outer, IN, "inst u = o(PAD2)\n"].concat();
    let nets = "net n {\nu.z -> TILE3/TWIN0\n}\nnet m {\nin.Z ~> u.i\n}\n\
                net k {\nu.w -> TILE3/TAP_OUT\n}\n";
    let nets_of = |items: String| {
        let flat = fabric.elaborated(&(items + nets)).replace("u/v/", "u/");
        flat[flat.find("\nnet").unwrap()..].to_owned()
    };
    assert_eq!(nets_of(nested), nets_of(direct));
}

#[rstest]
#[case::one_instance(
    "macro m {\ninst b = PAD(PAD1)\n}\ninst u = m(PAD2)",
    "inst u/b = PAD(PAD2)"
)]
#[case::named_one(
    "macro m<b> {\ninst a = MIX(MIX1)\ninst b = PAD(PAD1)\n}\ninst u = m(PAD2)",
    "inst u/a = MIX(MIX2)\ninst u/b = PAD(PAD2)"
)]
fn macro_is_placed_by_an_instance(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] parts: &str,
) {
    fabric.assert_parts(items, parts);
}

/// `x` is an instance of the imported file.
#[rstest]
#[case::in_its_file(
    "inst x = MIX(MIX1)\ninst u = m<AHEAD: 1>(x)",
    "",
    Ok("inst lib/u/a = MIX(MIX2)")
)]
#[case::in_the_main_file(
    "inst x = MIX(MIX1)",
    "inst u = lib/m<AHEAD: 1>(lib/x)",
    Err("unknown-start")
)]
fn start_is_a_name_of_the_same_file(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] library: &str,
    #[case] main: &str,
    #[case] expected: Result<&str, &'static str>,
) {
    let folder = tempfile::tempdir().unwrap();
    let library = anchored("") + library;
    let main = format!("import \"library.fasmpp\" as lib\n{main}");
    let files = [("top.fasmpp", main.as_str()), ("library.fasmpp", &library)];
    let design = load_design(&fabric.write_files(folder.path(), &files)).unwrap();
    match (elaborate(&design, &fabric.device()), expected) {
        (Ok(flat), Ok(part)) => assert!(flat.to_string().contains(&fabric.fill(part)), "{flat}"),
        (Err(error), Err(code)) => assert_eq!(codes(&error), [code]),
        (found, _) => panic!("{found:?}"),
    }
}
