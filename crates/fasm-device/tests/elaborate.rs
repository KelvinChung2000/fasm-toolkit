use fasm::{Design, Header, Item, Macro, MacroItem, Port, Version, load_design};
use fasm_device::{DesignError, RouteOptions, compile, elaborate, occupy, route, upgrade};
use rstest::rstest;
use std::borrow::Cow;
use std::fs;

mod common;
use common::names::{CELL, COLUMN, Names, ROW, anchored, codes};

const SOURCE: &str = "inst \"src\" MIX at MIX1 {\n}\ninst \"in\" PAD at PAD1 {\n}\n";

/// A net to `ci` of a copy in the second inner tile, and one to `en` of every copy.
fn inputs(first: &str, all: &str) -> String {
    format!(
        "net \"carry\" {{\n  route \"in\" Z -> TILE1 TWIN0 -> MEET -> port \"{first}\" \"ci\"\n}}\n\
         net \"on\" {{\n  route \"src\" O -> TILE1 TAP_OUT -> port \"{all}\" \"en\"\n}}\n"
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
        assert!(!flat.items.iter().any(|item| matches!(
            item,
            Item::Macro(_) | Item::Place(_) | Item::Chain(_) | Item::Include(_)
        )));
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
#[case::no_macros("inst \"mix\" MIX at MIX1 {\n}\nnet \"n\" fixed {\n}\n")]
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
        "inst \"{copy}/mix\" MIX at MIX{tile} {{\n  attr CLOCK = RISING\n}}\n\
         inst \"{copy}/pad\" PAD at PAD{tile} {{\n}}\n\
         net \"{copy}/co\" {{\n  route \"{copy}/pad\" Z -> TILE{tile} TWIN0 -> MEET\n{co}}}\n"
    )
}

#[rstest]
#[case::where_it_is_written(1)]
#[case::one_tile_on(2)]
#[case::three_tiles_on(4)]
fn copy_has_the_parts_of_its_macro(#[values(COLUMN, ROW)] fabric: Names, #[case] tile: u32) {
    let source = CELL.replace(" port \"ci\" at \"mix\" I0", "");
    let source = source.replace(" port \"en\" at \"mix\" I1", "");
    let items = format!("{source}place \"cell\" as \"u\" at MIX{tile}\n");
    let parts = format!(
        "inst \"u/mix\" MIX at MIX{tile} {{\n  attr CLOCK = RISING\n}}\n\
         inst \"u/pad\" PAD at PAD{tile} {{\n}}\n\
         net \"u/ci\" {{\n}}\nnet \"u/en\" {{\n}}\n\
         net \"u/co\" {{\n  route \"u/pad\" Z -> TILE{tile} TWIN0 -> MEET\n}}\n"
    );
    assert_eq!(fabric.elaborated(&items), fabric.design(&parts).to_string());
    let used = parts.replace("net \"u/ci\" {\n}\nnet \"u/en\" {\n}\n", "");
    let items = items.replace("  net \"ci\" {\n  }\n  net \"en\" {\n  }\n", "");
    fabric.assert_parts(&items, &used);
}

#[rstest]
fn pin_of_a_net_without_a_path_stays(#[values(COLUMN, ROW)] fabric: Names) {
    let net = |name: &str, pad: &str| {
        format!("net \"{name}\" {{\n  outpin \"{pad}\" Z\n  inpin \"{pad}\" D\n}}\n")
    };
    let pads = "inst \"b\" PAD at PAD1 {\n}\n";
    let source = anchored(&format!("{pads}{}", net("n", "b")));
    let flat = fabric.elaborated(&format!("{source}place \"m\" as \"u\" at MIX2\n"));
    let copy = "inst \"u/a\" MIX at MIX2 {\n}\ninst \"u/b\" PAD at PAD2 {\n}\n";
    let expected = fabric.design(&format!("{copy}{}", net("u/n", "u/b")));
    assert_eq!(flat, expected.to_string());
}

#[rstest]
fn chain_joins_each_copy_to_the_next(#[values(COLUMN, ROW)] fabric: Names) {
    let place = "place \"cell\" as \"u\" at MIX2, MIX3, MIX4\n";
    let chain = "chain \"u\" co -> ci\n";
    let items = [CELL, SOURCE, place, &inputs("u[0]", "u[*]"), chain].concat();
    let parts = [
        SOURCE,
        &cell_parts("u[0]", 2, "  route TILE2 MEET -> \"u[1]/mix\" I0\n"),
        &cell_parts("u[1]", 3, "  route TILE3 MEET -> \"u[2]/mix\" I0\n"),
        &cell_parts("u[2]", 4, ""),
        "net \"carry\" {\n  route \"in\" Z -> TILE1 TWIN0 -> MEET -> \"u[0]/mix\" I0\n}\n\
         net \"on\" {\n  route \"src\" O -> TILE1 TAP_OUT -> \"u[0]/mix\" I1\n  \
         route TILE1 TAP_OUT -> \"u[1]/mix\" I1\n  route TILE1 TAP_OUT -> \"u[2]/mix\" I1\n}\n",
    ];
    fabric.assert_parts(&items, &parts.concat());
}

/// A macro with ports at an output pin, an input pin and a wire.
const PINS: &str = "\
macro \"pins\" anchor \"mix\" {
  inst \"mix\" MIX at MIX1 {
  }
  inst \"pad\" PAD at PAD1 {
  }
  net \"z\" port \"z\" at \"pad\" Z {
  }
  net \"i\" port \"i\" at \"mix\" I0 {
  }
  net \"w\" port \"w\" at TILE1 TAP_OUT {
    route \"mix\" O -> TILE1 TAP_OUT
  }
}
";

const IN: &str = "inst \"in\" PAD at PAD1 {\n}\n";
const PINS_PARTS: &str = "inst \"u/mix\" MIX at MIX2 {\n}\ninst \"u/pad\" PAD at PAD2 {\n}\n";
const IN_TO_PIN: &str = "net \"m\" {\nroute \"in\" Z -> TILE1 TWIN0 -> MEET -> \"u/mix\" I0\n}\n";
const UNUSED_Z: &str = "net \"u/z\" {\noutpin \"u/pad\" Z\n}\n";
const UNUSED_W: &str = "net \"u/w\" {\nroute \"u/mix\" O -> TILE2 TAP_OUT\n}\n";

#[rstest]
#[case::unused_outputs(String::new(), [UNUSED_Z, UNUSED_W, IN_TO_PIN].concat())]
#[case::output_pin_starts_a_route(
    "net \"n\" {\nroute port \"u\" \"z\" -> TILE2 TWIN0 -> MEET\n}".to_owned(),
    [UNUSED_W, IN_TO_PIN, "net \"n\" {\nroute \"u/pad\" Z -> TILE2 TWIN0 -> MEET\n}"].concat()
)]
#[case::the_net_may_name_the_output_pin(
    "net \"n\" {\noutpin \"u/pad\" Z\nroute port \"u\" \"z\" -> TILE2 TAP\n}".to_owned(),
    [
        UNUSED_W,
        IN_TO_PIN,
        "net \"n\" {\noutpin \"u/pad\" Z\nroute \"u/pad\" Z -> TILE2 TAP\n}",
    ].concat()
)]
#[case::output_wire_starts_a_route(
    "net \"n\" {\nroute port \"u\" \"w\" -> TILE2 TAP_OUT\n}".to_owned(),
    [
        UNUSED_Z,
        IN_TO_PIN,
        "net \"n\" {\nroute TILE2 TAP_OUT -> TAP_OUT\nroute \"u/mix\" O -> TILE2 TAP_OUT\n}",
    ].concat()
)]
fn port_becomes_its_pin_or_its_wire(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] nets: String,
    #[case] flat_nets: String,
) {
    let place = "place \"pins\" as \"u\" at MIX2\n";
    let drive = IN_TO_PIN.replace("\"u/mix\" I0", "port \"u\" \"i\"");
    let items = [PINS, IN, place, &drive, &nets].concat();
    let parts = [IN, PINS_PARTS, &flat_nets].concat();
    fabric.assert_parts(&items, &parts);
}

#[rstest]
fn input_port_starts_a_branch_at_its_wire(#[values(COLUMN, ROW)] fabric: Names) {
    let nets = "net \"m\" {\nroute \"in\" Z -> TILE1 TWIN0 -> MEET -> port \"u\" \"i\"\n\
                route port \"u\" \"i\" -> TILE1 MEET\n}\n";
    let flat = fabric.elaborated(&[PINS, IN, "place \"pins\" as \"u\" at MIX2\n", nets].concat());
    let branch = "\n  route TILE2 MIX_I0 -> TILE1 MEET\n}";
    assert!(flat.contains(&fabric.fill(branch)), "{flat}");
}

#[rstest]
#[case::constant_net(
    "net \"n\" gnd {\nroute gnd -> port \"u\" \"i\"\n}",
    "net \"n\" gnd {\nroute gnd -> \"u/mix\" I0\n}"
)]
#[case::constant_in_the_macro_and_outside(
    "net \"n\" gnd {\nroute port \"u\" \"tie\" -> port \"u\" \"i\"\n}",
    "net \"n\" gnd {\nroute TILE2 TWIN0 -> \"u/mix\" I0\nroute gnd -> TILE2 TWIN0\n}"
)]
#[case::constant_in_the_macro(
    "net \"n\" {\nroute port \"u\" \"tie\" -> port \"u\" \"i\"\n}",
    "net \"n\" gnd {\nroute TILE2 TWIN0 -> \"u/mix\" I0\nroute gnd -> TILE2 TWIN0\n}"
)]
fn joined_net_takes_the_constant(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] net: &str,
    #[case] flat_net: &str,
) {
    let source = anchored(
        "net \"i\" port \"i\" at \"a\" I0 {\n}\n\
         net \"tie\" gnd port \"tie\" at TILE1 TWIN0 {\nroute gnd -> TILE1 TWIN0\n}",
    );
    let items = [&source, "place \"m\" as \"u\" at MIX2\n", net].concat();
    let flat = fabric.elaborated(&items.replace("\"a\"", "\"mix\""));
    let expected = fabric.design(flat_net).to_string();
    let (_, expected) = expected.split_once("\nnet").unwrap();
    assert!(flat.ends_with(expected), "{flat}");
}

/// A macro with its own `PAD`, and a cell in the next tile that takes its input from it.
const PAIR: &str = "\
macro \"pair\" anchor \"hub\" {
  inst \"hub\" PAD at PAD1 {
  }
  place \"cell\" as \"c\" at MIX2
  net \"link\" {
    route \"hub\" Z -> TILE1 TWIN0 -> MEET -> port \"c\" \"ci\"
  }
  net \"in\" port \"in\" at TILE2 MIX_I1 {
    route TILE2 MIX_I1 -> port \"c\" \"en\"
  }
  net \"out\" port \"out\" at TILE2 MEET {
    route port \"c\" \"co\" -> TILE2 MEET
  }
}
";

#[rstest]
fn nested_copy_moves_with_the_macro_around_it(#[values(COLUMN, ROW)] fabric: Names) {
    let items = [
        CELL,
        PAIR,
        SOURCE,
        "place \"pair\" as \"p\" at PAD3\n",
        "net \"on\" {\nroute \"src\" O -> TILE1 TAP_OUT -> port \"p\" \"in\"\n}\n",
    ];
    let parts = [
        SOURCE,
        "inst \"p/hub\" PAD at PAD3 {\n}\n\
         inst \"p/c/mix\" MIX at MIX4 {\nattr CLOCK = RISING\n}\n\
         inst \"p/c/pad\" PAD at PAD4 {\n}\n\
         net \"p/link\" {\nroute \"p/hub\" Z -> TILE3 TWIN0 -> MEET -> \"p/c/mix\" I0\n}\n\
         net \"p/out\" {\nroute TILE4 MEET -> MEET\n\
         route \"p/c/pad\" Z -> TILE4 TWIN0 -> MEET\n}\n\
         net \"on\" {\nroute \"src\" O -> TILE1 TAP_OUT -> TILE4 MIX_I1\n\
         route TILE4 MIX_I1 -> \"p/c/mix\" I1\n}\n",
    ];
    fabric.assert_parts(&items.concat(), &parts.concat());
}

#[rstest]
fn fixed_copy_has_fixed_nets(#[values(COLUMN, ROW)] fabric: Names) {
    let items = [
        CELL,
        PAIR,
        SOURCE,
        "place \"pair\" as \"p\" at PAD2 fixed\n",
        "net \"on\" {\nroute \"src\" O -> TILE1 TAP_OUT -> port \"p\" \"in\"\n}\n",
    ];
    let flat = fabric.elaborated(&items.concat());
    let nets: Vec<_> = flat
        .lines()
        .filter(|line| line.starts_with("net"))
        .collect();
    assert_eq!(
        nets,
        [
            "net \"p/link\" fixed {",
            "net \"p/out\" fixed {",
            "net \"on\" {"
        ]
    );
}

#[rstest]
fn net_outside_joins_a_chain_that_is_not_on_one_node(#[values(COLUMN, ROW)] fabric: Names) {
    let nets = "net \"n\" {\nroute port \"u[0]\" \"z\" -> TILE2 TWIN0 -> MEET -> port \"u[1]\" \"i\"\n}\n\
                net \"m\" {\nroute \"in\" Z -> TILE1 TWIN0 -> MEET -> port \"u[0]\" \"i\"\n}\n";
    let place = "place \"pins\" as \"u\" at MIX2, MIX3\n";
    let open = [PINS, IN, place, nets].concat();
    let joined = open.clone() + "chain \"u\" z -> i\n";
    assert_eq!(fabric.elaborated(&joined), fabric.elaborated(&open));
    assert_eq!(fabric.features(&joined), fabric.features(&open));
}

/// A macro with an output pin `z` in one tile and the wire `w` that it always drives in another.
fn always(pin_tile: u32, wire_tile: u32) -> String {
    anchored(&format!(
        "inst \"p\" PAD at PAD{pin_tile} {{\n}}\n\
         net \"z\" port \"z\" at \"p\" Z {{\n}}\n\
         net \"w\" port \"w\" at TILE{wire_tile} TWIN0 {{\nroute TILE{wire_tile} TWIN0 -> MEET\n}}"
    ))
}

#[rstest]
#[case::from_the_pin(always(2, 1), "PAD1", r#"port "u[0]" "w""#, "z -> w", "MIX1, MIX2, MIX3", [2, 3])]
#[case::to_the_pin(always(1, 2), "PAD4", r#"port "u[2]" "w""#, "w -> z", "MIX1, MIX2, MIX3", [2, 3])]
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
        "{source}place \"m\" as \"u\" at {sites}\ninst \"in\" PAD at {driver} {{\n}}\n\
         net \"n\" {{\nroute \"in\" Z -> {open}\n}}\n"
    );
    let joined = fabric.features(&format!("{items}chain \"u\" {chain}\n"));
    let flat = fabric.elaborated(&format!("{items}chain \"u\" {chain}\n"));
    for tile in tiles {
        assert!(joined.contains(&fabric.fill(&format!("TILE{tile}.TWIN0>MEET"))));
        let route = format!("\" Z -> TILE{tile} TWIN0\n");
        assert!(flat.contains(&fabric.fill(&route)), "{flat}");
    }
}

#[rstest]
fn chain_joins_a_slice_of_ports(#[values(COLUMN, ROW)] fabric: Names) {
    let bits = anchored(
        "inst \"p\" PAD at PAD1 {\n}\n\
         net \"o1\" port \"o[1]\" at TILE1 MEET {\nroute \"p\" Z -> TILE1 TWIN0 -> MEET\n}\n\
         net \"o0\" port \"o[0]\" at TILE1 TAP_OUT {\nroute \"a\" O -> TILE1 TAP_OUT\n}\n\
         net \"i1\" port \"i[1]\" at \"a\" I1 {\n}\n\
         net \"i0\" port \"i[0]\" at \"a\" I0 {\n}",
    );
    let place = "place \"m\" as \"u\" at MIX1, MIX2\n\
                 net \"z\" gnd {\nroute gnd -> port \"u[0]\" \"i[0]\"\nroute gnd -> port \"u[0]\" \"i[1]\"\n}\n";
    let flat = fabric.elaborated(&[&bits, place, "chain \"u\" o[1:0] -> i[0:1]\n"].concat());
    for joined in [
        "  route TILE1 MEET -> \"u[1]/a\" I0\n",
        "  route TILE1 TAP_OUT -> \"u[1]/a\" I1\n",
    ] {
        assert!(flat.contains(&fabric.fill(joined)), "{flat}");
    }
}

#[rstest]
fn gap_in_a_macro_moves_but_does_not_compile(#[values(COLUMN, ROW)] fabric: Names) {
    let source = anchored("net \"n\" {\nroute \"a\" O ~> TILE1 TAP\n}");
    let items = source + "place \"m\" as \"u\" at MIX2\n";
    let flat = fabric.elaborated(&items);
    let gap = fabric.fill("\n  route \"u/a\" O ~> TILE2 TAP\n");
    assert!(flat.contains(&gap), "{flat}");
    fabric.assert_part_fault(
        &items,
        "line 7 (via place \"u\" on line 10): the route from \"u/a\" O to TILE2 TAP is open. Run `route` to fill it, or write its steps",
        &["open-gap"],
    );
}

#[rstest]
fn macro_that_nothing_places_leaves_no_parts(#[values(COLUMN, ROW)] fabric: Names) {
    fabric.assert_parts(&[CELL, PAIR, SOURCE].concat(), SOURCE);
}

#[rstest]
#[case::direct(
    "macro \"m\" anchor \"a\" {\ninst \"a\" MIX at MIX1 {\n}\nplace \"m\" as \"u\" at MIX2\n}",
    "line 6: macro 'm' places itself, as m -> m. Remove one of these `place` statements"
)]
#[case::through_another(
    "macro \"m\" anchor \"a\" {\ninst \"a\" MIX at MIX1 {\n}\nplace \"n\" as \"u\" at MIX2\n}\n\
     macro \"n\" anchor \"a\" {\ninst \"a\" MIX at MIX1 {\n}\nplace \"m\" as \"u\" at MIX2\n}",
    "line 11: macro 'm' places itself, as m -> n -> m. Remove one of these `place` statements"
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
    anchored("") + "place \"m\" as \"u\" at MIX1\nplace \"m\" as \"u\" at MIX2",
    "line 9: copy 'u' is there twice. The other one is on line 8. Rename one of them",
    "declared-twice"
)]
#[case::port_twice(
    anchored("net \"x\" port \"p\" at \"a\" I0 {\n}\nnet \"y\" port \"p\" at \"a\" I1 {\n}"),
    "line 8: port 'p' is there twice. The other one is on line 6. Rename one of them",
    "declared-twice"
)]
#[case::unknown_macro(
    anchored("") + "place \"n\" as \"u\" at MIX1",
    "line 8: no macro is called 'n'. The macros are m",
    "unknown-macro"
)]
#[case::no_macros(
    "place \"n\" as \"u\" at MIX1".to_owned(),
    "line 3: no macro is called 'n'. There are no macros",
    "unknown-macro"
)]
#[case::unknown_copy(
    anchored("") + "place \"m\" as \"u\" at MIX1\nplace \"m\" as \"v\" at MIX2, MIX3\n\
     net \"n\" {\nroute port \"w\" \"p\" -> TILE1 TAP\n}",
    "line 11: no copy is called 'w'. The copies are u, v[0] to v[1]",
    "unknown-copy"
)]
#[case::array_without_its_index(
    anchored("") + "place \"m\" as \"u\" at MIX1, MIX2\nnet \"n\" {\nroute port \"u\" \"p\" -> TILE1 TAP\n}",
    "line 10: no copy is called 'u'. The copies are u[0] to u[1]",
    "unknown-copy"
)]
#[case::unknown_array(anchored("") + "chain \"u\" a -> b", "line 8: no copy is called 'u'. There are no copies", "unknown-copy")]
#[case::unknown_port(
    anchored("net \"x\" port \"p\" at \"a\" O {\n}") + "place \"m\" as \"u\" at MIX1\nnet \"n\" {\nroute port \"u\" \"q\" -> TILE1 TAP\n}",
    "line 11: copy 'u' has no port 'q'. The ports are p",
    "unknown-port"
)]
#[case::no_ports(
    anchored("") + "place \"m\" as \"u\" at MIX1\nnet \"n\" {\nroute port \"u\" \"q\" -> TILE1 TAP\n}",
    "line 10: copy 'u' has no port 'q'. There are no ports",
    "unknown-port"
)]
#[case::unknown_anchor(anchored("").replace("anchor \"a\"", "anchor \"b\""), "line 3: the anchor 'b' of macro 'm' is not one of its instances. The instances are a", "unknown-anchor")]
#[case::port_at_an_unknown_instance(
    anchored("net \"x\" port \"p\" at \"b\" O {\n}"),
    "line 6: no instance is called 'b'",
    "unknown-instance"
)]
#[case::port_at_an_unknown_pin(
    anchored("net \"x\" port \"p\" at \"a\" Q {\n}"),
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
    anchored("inst \"b\" PAD at PAD3 {\n}"),
    "MIX2, MIX4",
    "line 6 (via place \"u[1]\" on line 9): site PAD3 of copy 'u[1]' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
    "outside-grid"
)]
#[case::wire_outside_the_grid(
    anchored("net \"n\" {\npip TILE3 TWIN0 -> TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via place \"u[1]\" on line 10): tile TILE3 of copy 'u[1]' moves to PLACE_7, which is outside the grid of GRID tiles. Choose another site for the copy",
    "outside-grid"
)]
#[case::site_of_another_type(
    anchored("inst \"b\" MIX at MIX2 {\n}"),
    "MIX2, MIX4",
    "line 6 (via place \"u[1]\" on line 9): site MIX2 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::site_that_is_not_there(
    anchored("inst \"b\" PAD at PAD2 {\n}"),
    "MIX2, MIX4",
    "line 6 (via place \"u[1]\" on line 9): site PAD2 of copy 'u[1]' moves to tile LAST, which has no such site. Choose another site for the copy",
    "moved-site-missing"
)]
#[case::wire_that_is_not_there(
    anchored("net \"n\" {\nroute TILE1 TWIN0 -> TILE2 TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via place \"u[1]\" on line 10): wire TILE2 TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::wire_of_a_pip(
    anchored("net \"n\" {\npip TILE2 TWIN0 -> TAP\n}"),
    "MIX2, MIX4",
    "line 7 (via place \"u[1]\" on line 10): wire TILE2 TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::wire_of_a_port(
    anchored("net \"n\" port \"p\" at TILE2 TAP {\noutpin \"a\" O\n}"),
    "MIX2, MIX4",
    "line 6 (via place \"u[1]\" on line 10): wire TILE2 TAP of copy 'u[1]' moves to tile LAST, which has no such wire. Choose another site for the copy",
    "moved-wire-missing"
)]
#[case::site_of_a_through_step(
    anchored("net \"n\" {\nroute TILE2 TWIN0 -> TILE1 TWIN0 -> through MIX2 I O\n}"),
    "MIX2, MIX4",
    "line 7 (via place \"u[1]\" on line 10): site MIX2 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::anchor_at_another_index(
    anchored(""),
    "MIX2, PAD2",
    "line 8: the anchor MIX1 of copy 'u[1]' cannot move to PAD2, which has another place in its tile. Choose MIX2",
    "anchor-site"
)]
#[case::anchor_with_no_site_in_the_tile(
    anchored("").replace("MIX at MIX1", "PAD at PAD1"), "PAD2, LAST_SITE", "line 8: the anchor PAD1 of copy 'u[1]' cannot move to LAST_SITE, which has another place in its tile. Choose a site in another tile", "anchor-site"
)]
#[case::anchor_at_another_type(
    anchored(""),
    "MIX2, LAST_SITE",
    "line 8: site MIX1 of copy 'u[1]' is a MIX, but moves to LAST_SITE, which is a KNOB. Choose another site for the copy",
    "moved-site-type"
)]
#[case::site_of_another_type_than_the_text_says(
    anchored("inst \"b\" MIX at PAD1 {\n}"),
    "MIX2",
    "line 6 (via place \"u\" on line 9): site PAD2 is a PAD, not a MIX",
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
    let items = format!("{source}place \"m\" as \"u\" at {sites}\n");
    fabric.assert_fault(&items, fault, &[code]);
}

#[rstest]
#[case::nets_of_a_chain(
    [CELL, "place \"cell\" as \"u\" at MIX2, MIX3\nnet \"g\" gnd {\n\
      route gnd -> port \"u[*]\" \"en\"\nroute gnd -> port \"u[0]\" \"ci\"\n}\n\
      net \"a\" {\nroute port \"u[0]\" \"co\" -> TILE2 TWIN1\n}\n\
      net \"b\" gnd {\nroute gnd -> port \"u[1]\" \"ci\"\n}\n\
      chain \"u\" co -> ci"].concat(),
    "line 28: port 'ci' of copy 'u[1]' is in net 'a' and in net 'b'. Join it in one of them",
    "port-in-two-nets"
)]
#[case::open_chain_with_an_input_that_nothing_else_reaches(
    [PINS, IN, "place \"pins\" as \"u\" at MIX2, MIX3\n", "net \"m\" {\n\
      route \"in\" Z -> TILE1 TWIN0 -> MEET -> port \"u[0]\" \"i\"\n}\nchain \"u\" z -> i"].concat(),
    "line 22: neither a net nor PIPs without bits join `port \"u[0]\" \"z\"` and `port \"u[1]\" \"i\"`. Run `route` to add a net, or write one",
    "open-chain"
)]
#[case::two_constants(
    anchored("net \"t\" gnd port \"t\" at TILE1 TAP {\nroute gnd -> TILE1 TAP\n}")
        + "place \"m\" as \"u\" at MIX2\nnet \"n\" vcc {\nroute port \"u\" \"t\" -> TILE2 TAP_OUT\n}",
    "line 12: net 'n' has 2 drivers. Give it one outpin, or make it a gnd or vcc net",
    "not-one-driver"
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
macro \"m\" anchor \"a\" {
inst \"a\" MIX at MIX1 {
}
net \"i\" port \"i\" at \"a\" I0 {
}
net \"o\" port \"o\" at \"a\" O {
}
}
place \"m\" as \"u\" at MIX2, MIX3
net \"g\" gnd {
route gnd -> port \"u[*]\" \"i\"
}
";

#[rstest]
#[case::two_nets(
    "net \"n\" gnd {\nroute gnd -> port \"u[0]\" \"i\"\n}",
    "line 16: port 'i' of copy 'u[0]' is in net 'n' and in net 'g'. Join it in one of them",
    "port-in-two-nets"
)]
#[case::every_copy_at_the_start(
    "net \"n\" {\nroute port \"u[*]\" \"o\" -> TILE2 TAP_OUT\n}",
    "line 16: `port \"u[*]\" \"o\"` stands for every copy, so it can only be the last step of a route. Name one copy",
    "ports-inside-route"
)]
#[case::every_copy_in_the_middle(
    "net \"n\" {\nroute TILE2 TAP -> port \"u[*]\" \"o\" -> TILE2 TAP_OUT\n}",
    "line 16: `port \"u[*]\" \"o\"` stands for every copy, so it can only be the last step of a route. Name one copy",
    "ports-inside-route"
)]
#[case::open_chain(
    "chain \"u\" o -> o",
    "line 15: neither a net nor PIPs without bits join `port \"u[0]\" \"o\"` and `port \"u[1]\" \"o\"`. Run `route` to add a net, or write one",
    "open-chain"
)]
#[case::chain_of_one_copy(
    "place \"m\" as \"v\" at MIX1\nnet \"n\" gnd {\nroute gnd -> port \"v\" \"i\"\n}\nchain \"v\" o -> i",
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
    "net \"n\" {\n}",
    "line 15: net 'n' has the port 'i', but only a net in a macro can have one",
    "port-outside-macro"
)]
#[case::uneven_chain(
    "chain \"u\" o -> i",
    "line 15: `chain` joins 1 ports to 3. Give both sides the same number",
    "uneven-chain"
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
    "place \"cell\" as \"u\" at MIX2",
    "line 9 (via place \"u\" on line 31): input port 'ci' of copy 'u' is not connected. End a route at it\n\
     line 11 (via place \"u\" on line 31): input port 'en' of copy 'u' is not connected. End a route at it",
    &["unconnected-port"; 2]
)]
#[case::in_a_copy_in_a_copy(
    "place \"pair\" as \"p\" at PAD2",
    "line 24 (via place \"p\" on line 31): input port 'in' of copy 'p' is not connected. End a route at it",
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
macro \"m\" anchor \"a\" {
  inst \"a\" MIX at MIX1 {
    attr TYPO = 1
  }
}
";

const SETTING_FAULT: &str = "has no setting 'TYPO'. Its settings are CLOCK, TABLE, LEVEL";

#[rstest]
#[case::nothing_places_it("", format!("line 5: site MIX1 {SETTING_FAULT}"))]
#[case::each_copy_has_it(
    "place \"m\" as \"u\" at MIX2, MIX3",
    format!(
        "line 5 (via place \"u[0]\" on line 8): site MIX2 {SETTING_FAULT}\n\
         line 5 (via place \"u[1]\" on line 8): site MIX3 {SETTING_FAULT}"
    )
)]
#[case::copy_in_a_copy(
    "macro \"o\" anchor \"b\" {\ninst \"b\" PAD at PAD1 {\n}\nplace \"m\" as \"v\" at MIX2\n}\n\
     place \"o\" as \"u\" at PAD3",
    format!("line 5 (via place \"u/v\" on line 11, place \"u\" on line 13): site MIX4 {SETTING_FAULT}")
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
    "place \"m\" as \"u\" at MIX2\nplace \"m\" as \"v\" at MIX2",
    "line 4 (via place \"v\" on line 9): site MIX2 already holds 'u/a'",
    "site-taken"
)]
#[case::copy_and_instance(
    "place \"m\" as \"u\" at MIX2\ninst \"b\" MIX at MIX2 {\n}",
    "line 9: site MIX2 already holds 'u/a'",
    "site-taken"
)]
#[case::name_of_a_part(
    "place \"m\" as \"u\" at MIX2\ninst \"u/a\" MIX at MIX3 {\n}",
    "line 9: instance 'u/a' is placed twice",
    "placed-twice"
)]
fn copies_that_overlap(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] items: &str,
    #[case] fault: &str,
    #[case] code: &'static str,
) {
    let source = anchored("").replace("}\n}", "attr CLOCK = RISING\n}\n}");
    fabric.assert_part_fault(&[&source, items].concat(), fault, &[code]);
}

/// Checks the macros of `library.fasmpp`, which the main file calls `lib/m`.
#[rstest]
#[case::fault_of_a_part(
    "PART",
    "attr TYPO = 1",
    "place \"lib/m\" as \"u\" at MIX2",
    format!("line 5 of DIR/library.fasmpp (via place \"u\" on line 4): site MIX2 {SETTING_FAULT}"),
    "unknown-setting"
)]
#[case::fault_where_it_is_written(
    "PART",
    "attr TYPO = 1",
    "",
    format!("line 5 of DIR/library.fasmpp: site MIX1 {SETTING_FAULT}"),
    "unknown-setting"
)]
#[case::name_that_is_there_twice(
    "PART",
    "",
    "macro \"lib/m\" anchor \"a\" {\ninst \"a\" MIX at MIX1 {\n}\n}",
    "line 4: macro 'lib/m' is there twice. The other one is on line 3 of DIR/library.fasmpp. Rename one of them".to_owned(),
    "declared-twice"
)]
#[case::another_part(
    "elsewhere",
    "",
    "place \"lib/m\" as \"u\" at MIX2",
    "line 2 of DIR/library.fasmpp: the design targets elsewhere, but the device is PART".to_owned(),
    "wrong-part"
)]
fn fault_names_the_included_file(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] part: &str,
    #[case] statement: &str,
    #[case] items: &str,
    #[case] fault: String,
    #[case] code: &'static str,
) {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, part: &str, items: &str| {
        let text = format!("fasmpp 2\ndesign \"d\" part \"{part}\"\n{items}\n");
        let path = folder.path().join(name);
        fs::write(&path, fabric.fill(&text)).unwrap();
        path
    };
    let source =
        format!("macro \"m\" anchor \"a\" {{\ninst \"a\" MIX at MIX1 {{\n{statement}\n}}\n}}");
    write("library.fasmpp", part, &source);
    let main = write(
        "top.fasmpp",
        "PART",
        &format!("include \"library.fasmpp\" as \"lib\"\n{items}"),
    );
    let design = load_design(&main).unwrap();
    let error = compile(&design, &fabric.device()).unwrap_err();
    let fault = fabric
        .fill(&fault)
        .replace("DIR", &folder.path().display().to_string());
    assert_eq!((error.to_string(), codes(&error)), (fault, vec![code]));
}

#[rstest]
fn include_that_is_not_read_is_a_fault(#[values(COLUMN, ROW)] fabric: Names) {
    fabric.assert_fault(
        "include \"lib.fasmpp\"\nplace \"m\" as \"u\" at MIX1",
        "line 3: the file 'lib.fasmpp' is not read. Read the design with `load_design`",
        &["unread-include"],
    );
}

#[rstest]
fn include_alone_that_is_not_read_is_a_fault(#[values(COLUMN, ROW)] fabric: Names) {
    let design = fabric.design("include \"lib.fasmpp\"\n");
    let device = fabric.device();
    let errors = [
        route(&design, &device, &RouteOptions::default()).unwrap_err(),
        upgrade(&design, &device).unwrap_err(),
        elaborate(&design, &device).unwrap_err(),
    ];
    for error in errors {
        assert_eq!(codes(&error), ["unread-include"]);
    }
}

#[rstest]
fn every_new_item_needs_version_2(#[values(COLUMN, ROW)] fabric: Names) {
    let mut design = fabric.design(&[CELL, "place \"cell\" as \"u\" at MIX2\n"].concat());
    design.header = Some(Header {
        version: Version::V1,
        ..design.header.unwrap()
    });
    let error = elaborate(&design, &fabric.device()).unwrap_err();
    let needed = "needs FASM++ 2. Give the design a header with that version";
    assert_eq!(
        (error.to_string(), codes(&error)),
        (
            format!("line 3: `macro` {needed}\nline 17: `place` {needed}"),
            vec!["needs-version-2"; 2]
        )
    );
    fabric.assert_every_command_fails(&design, &error);
}

#[rstest]
#[case::macros(CELL, &[(3, "macro")])]
#[case::place_and_chain(
    "place \"m\" as \"u\" at MIX2, MIX3\nchain \"u\" a -> b",
    &[(3, "place"), (4, "chain")]
)]
#[case::port("net \"n\" {\nroute port \"u\" \"a\" -> TILE1 TAP\n}", &[(3, "port")])]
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
