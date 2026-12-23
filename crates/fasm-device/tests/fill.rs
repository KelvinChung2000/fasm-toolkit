use fasm::{Design, load_design};
use fasm_device::{DesignError, RouteOptions, RouteSearch, compile, occupy, route};
use rstest::rstest;
use std::fs;

mod common;
use common::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, codes};

/// Lines 3 to 6 of a design.
const PADS: &str = "inst in = PAD(PAD1) {\n}\ninst o = PAD(PAD2) {\n}\n";

/// A macro that drives a wire of another tile. Its route is on line 7 of a design that starts
/// with it, and what comes next is on line 10.
fn sender(link: &str, to: &str) -> String {
    format!(
        "macro m<a> {{\n  inst a = PAD(PAD1) {{\n  }}\n  net n {{\n    \
         a.Z {link} {to} # sent\n  }}\n}}\n"
    )
}

/// A macro with an output `co`, and an input `ci` with a gap to it from outside.
const LINK: &str = "\
macro link<a> {
  inst a = PAD(PAD1) {
  }
  port co = a.Z as o {
  }
  port ci = TILE1/GOAL as i {
  }
}
";

fn every_net() -> RouteOptions {
    RouteOptions::default()
}

fn only(nets: &[&str]) -> RouteOptions {
    RouteOptions {
        nets: nets.iter().map(|&net| net.to_owned()).collect(),
    }
}

/// A net from the pad `in` with `routes`, after the pads.
fn net(routes: &str) -> String {
    format!("{PADS}net \"n\" {{\n{routes}\n}}\n")
}

impl Names {
    fn routed(&self, design: &Design, options: &RouteOptions) -> Result<Design, DesignError> {
        route(design, &self.device(), options)
    }

    /// `route` turns `before` into `after`, which compiles and has nothing left to fill.
    fn assert_routed(&self, before: &str, after: &str) {
        let found = self.routed(&self.design(before), &every_net());
        let found = found.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(found.to_string(), self.design(after).to_string());
        let written = fasm::parse_design(&found.to_string()).unwrap();
        compile(&written, &self.device()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(self.routed(&written, &every_net()).unwrap(), written);
    }

    fn assert_fault(&self, items: &str, faults: &str, expected: &[&str]) {
        let error = self.routed(&self.design(items), &every_net()).unwrap_err();
        assert_eq!(
            (error.to_string(), codes(&error)),
            (self.fill(faults), expected.to_vec())
        );
    }
}

#[rstest]
#[case::over_a_wire_of_all_tiles("  in.Z ~> TILE3/GOAL", "  in.Z -> TILE1/RAIL -> TILE3/GOAL")]
#[case::from_a_wire(
    "  in.Z -> TILE1/TWIN0\n  TILE1/TWIN0 ~> TILE3/GOAL",
    "  in.Z -> TILE1/TWIN0\n  TILE1/TWIN0 -> RAIL -> TILE3/GOAL"
)]
#[case::through_a_site(
    "  in.Z ~> TILE4/MIX_I1",
    "  in.Z -> TILE1/TAP -> MIX1(I -> O) -> TILE4/MIX_I1"
)]
#[case::before_a_step(
    "  in.Z ~> TILE2/EAST -> TILE3/GOAL",
    "  in.Z -> TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::after_a_step(
    "  in.Z -> TILE1/TWIN0 -> EAST ~> TILE3/EAST",
    "  in.Z -> TILE1/TWIN0 -> EAST -> TILE2/EAST -> TILE3/EAST"
)]
#[case::twice_in_one_route(
    "  in.Z ~> TILE2/EAST ~> TILE4/GOAL # both",
    "  in.Z -> TILE1/EAST -> TILE2/EAST -> TILE3/EAST -> TILE4/GOAL # both"
)]
#[case::to_a_wire_of_the_net(
    "  in.Z -> TILE1/EAST\n  in.Z ~> TILE2/WEST",
    "  in.Z -> TILE1/EAST\n  in.Z -> TILE1/EAST -> TILE2/WEST"
)]
#[case::from_the_rest_of_the_net(
    "  # first\n  in.Z ~> TILE3/GOAL\n  # second\n  in.Z ~> TILE4/GOAL # last",
    "  # first\n  in.Z -> TILE1/RAIL -> TILE3/GOAL\n  # second\n  \
     TILE4/RAIL -> GOAL # last"
)]
fn gap_gets_the_steps_of_a_shortest_path(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] before: &str,
    #[case] after: &str,
) {
    fabric.assert_routed(&net(before), &net(after));
}

#[rstest]
#[case::straight("MEET", "TILE/TWIN0 -> MEET")]
#[case::through_a_site("TAP_OUT", "TILE/TAP -> MIX_SITE(I -> O) -> TILE/TAP_OUT")]
fn gap_within_one_tile(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] to: &str,
    #[case] steps: &str,
) {
    let design = |route: &str| common::names::net(&format!("  pad.Z {route}"));
    let steps = steps.replace(" -> TILE/TAP_OUT", " -> TAP_OUT");
    let found = fabric.routed(
        &fabric.design(&design(&format!("~> TILE/{to}"))),
        &every_net(),
    );
    let expected = fabric.design(&design(&format!("-> {steps}")));
    assert_eq!(found.unwrap().to_string(), expected.to_string());
}

const SINK: &str = "inst m = MIX(MIX2) {\n}\n";

/// `I0` of `MIX2` is on one node with `MEET` of the first tile.
#[rstest]
fn pins_of_a_net_without_a_path_get_routes(#[values(COLUMN, ROW)] fabric: Names) {
    let design = |first: &str, second: &str| {
        let pins =
            format!("  outpin in.Z # from\n  # first\n  {first} in.D # one\n  {second} m.I0");
        SINK.to_owned() + &net(&pins)
    };
    fabric.assert_routed(
        &design("inpin", "inpin"),
        &design("in.Z -> TILE1/TWIN0 -> MEET ->", "TILE2/MIX_I0 ->"),
    );
}

/// `O` of `MIX1` and `I1` of `MIX2` are on one node.
#[rstest]
fn pin_on_the_node_of_the_driver_is_reached(#[values(COLUMN, ROW)] fabric: Names) {
    let design = format!(
        "{SINK}inst d = MIX(MIX1) {{\n}}\n\
         net n {{\n  outpin d.O\n  inpin m.I1\n}}\n"
    );
    fabric.assert_routed(&design, &design);
}

/// `O` of `MIX1` is on one node with `I1` of the tiles after it, so nothing is open between them.
#[rstest]
#[case::pin("net n = d.O ~> m.I1", "net n = d.O -> m.I1")]
#[case::list(
    "net n = d.O ~> [m.I1, e.I1] # both",
    "net n { # both\n  d.O -> m.I1\n  d.O -> e.I1\n}"
)]
#[case::steps_on_the_node(
    "net n = d.O ~> TILE1/TAP_OUT ~> m.I1",
    "net n = d.O -> TILE1/TAP_OUT -> m.I1"
)]
fn gap_between_two_names_of_one_node_is_not_open(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] before: &str,
    #[case] after: &str,
) {
    let around = |net: &str| format!("{SINK}inst d = MIX(MIX1)\ninst e = MIX(MIX3)\n{net}\n");
    let items = around(before);
    fabric.assert_routed(&items, &around(after));
    let [open, joined] = [&items, &around(after)]
        .map(|items| compile(&fabric.design(items), &fabric.device()).unwrap());
    assert_eq!(open, joined);

    let folder = tempfile::tempdir().unwrap();
    let files = [
        ("top.fasmpp", "import \"library.fasmpp\"\n"),
        ("library.fasmpp", &items),
    ];
    let main = load_design(&fabric.write_files(folder.path(), &files)).unwrap();
    assert_eq!(fabric.routed(&main, &every_net()).unwrap(), main);
}

#[rstest]
fn pin_of_a_constant_net_gets_a_route() {
    let design = |pin: &str| {
        format!("inst i = SLICEL(SLICE_X3Y0) {{\n}}\nnet zero = 1'b0 {{\n  {pin} i.A2\n}}\n")
    };
    TWO_TILE.assert_routed(&design("inpin"), &design("1'b0 -> TILE/LUT_IN2 ->"));
}

/// A net of the pad `a` to a pin of its own.
fn loop_back(net: &str, driver: &str, sink: &str) -> String {
    format!("net {net} {{\n  {driver}{sink} a.D\n}}\n")
}

const OVER_MEET: &str = "a.Z -> TILE1/TWIN0 -> MEET ->";

#[rstest]
#[case::not_placed("")]
#[case::placed("inst u = m([PAD2, PAD3])\n")]
fn pin_in_a_macro_gets_its_route_there(#[values(COLUMN, ROW)] fabric: Names, #[case] places: &str) {
    let design = |sink| {
        let net = loop_back("n", "outpin a.Z\n  ", sink);
        format!("macro m<a> {{\ninst a = PAD(PAD1) {{\n}}\n{net}}}\n{places}")
    };
    fabric.assert_routed(&design("inpin"), &design(OVER_MEET));
}

#[rstest]
#[case::output_pin("a.Z")]
#[case::wire("TILE1/TWIN0")]
fn pin_of_a_net_that_only_a_port_drives_is_not_reached(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values("", "inst u = m(PAD2)\n")] places: &str,
    #[case] port: &str,
) {
    let net = loop_back("n", "", "inpin").replace("net n", &format!("port p = {port} as n"));
    let design = fabric.design(&format!(
        "macro m<a> {{\ninst a = PAD(PAD1) {{\n}}\n{net}}}\n{places}"
    ));
    for error in [
        compile(&design, &fabric.device()).unwrap_err(),
        fabric.routed(&design, &every_net()).unwrap_err(),
    ] {
        let is_expected = |code| ["unreached-sink", "unconnected-port"].contains(&code);
        assert!(codes(&error).into_iter().all(is_expected), "{error}");
    }
}

#[rstest]
fn pins_of_the_other_nets_stay(#[values(COLUMN, ROW)] fabric: Names) {
    let design = |sink| {
        let pad = "inst a = PAD(PAD1) {\n}\ninst b = PAD(PAD2) {\n}\n";
        let other = loop_back("other", "outpin a.Z\n  ", "inpin");
        let driver = "outpin b.Z\n  ";
        let mine = loop_back("mine", driver, sink).replace("a.D", "b.D");
        fabric.design(&format!("{pad}{other}{mine}"))
    };
    let found = fabric.routed(&design("inpin"), &only(&["mine"]));
    let expected = design("b.Z -> TILE2/TWIN0 -> MEET ->");
    let found = found.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(found.to_string(), expected.to_string());
}

#[rstest]
fn constant_leaves_a_tie_off() {
    let design = |link| format!("net zero {{\n  1'b0 {link} TILE/B\n}}\n");
    let found = TWO_TILE.routed(&TWO_TILE.design(&design("~>")), &every_net());
    let expected = TWO_TILE.design(&design("->"));
    assert_eq!(found.unwrap().to_string(), expected.to_string());
}

#[rstest]
fn filled_route_has_the_pips_that_a_search_finds(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values(
        "TILE1/EAST",
        "TILE3/GOAL",
        "TILE4/EAST",
        "TILE4/MAZE",
        "TILE3/FAR_END"
    )]
    to: &str,
) {
    let (device, to) = (fabric.device(), fabric.fill(to));
    let node = |name: &str| {
        let (tile, wire) = name.split_once('/').unwrap();
        device.node(device.wire(device.tile(tile).unwrap(), wire).unwrap())
    };
    let empty = occupy(&fabric.design(""), &device).unwrap();
    let from = node(&fabric.fill("TILE1/PAD_OUT"));
    let search = RouteSearch::new(from, node(&to), &empty, 20).unwrap();
    let pips = search.routes().next().unwrap().into_iter().skip(1);
    let mut lines: Vec<_> = (pips.map(|pip| device.pip_name(pip)))
        .map(|pip| format!("{}.{}.{}", pip.tile, pip.destination, pip.source))
        .collect();
    lines.sort();
    let design = net(&format!("  in.Z ~> {to}"));
    let found = fabric.routed(&fabric.design(&design), &every_net());
    let compiled = compile(&found.unwrap(), &device).unwrap();
    let text = fasm::to_canonical_text(compiled);
    assert_eq!(text.lines().collect::<Vec<_>>(), lines);
}

/// The path over `RAIL` is the shortest, then the one over `EAST`, then the one over `FAR`.
#[rstest]
#[case::driven_node(
    "net o {\n  o.Z -> TILE2/TWIN0 -> RAIL\n}\n",
    "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::node_that_a_later_net_needs(
    "net o {\n  o.Z -> TILE2/TWIN0\n  TILE2/TWIN0 -> RAIL\n}\n",
    "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::reserved_wire("reserve TILE4/RAIL\n", "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL")]
#[case::reserved_tile(
    "reserve TILE2..TILE2\n",
    "TILE1/SIDE -> SIDE_END -> FAR -> TILE3/GOAL"
)]
#[case::exempt_wire(
    "reserve TILE2..TILE4 except [RAIL, GOAL]\n",
    "TILE1/RAIL -> TILE3/GOAL"
)]
fn path_goes_around_what_is_taken(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] others: &str,
    #[case] steps: &str,
) {
    let pad = "inst in = PAD(PAD1) {\n}\n";
    let pads = if others.contains("net o ") { PADS } else { pad };
    let design = |route: &str| format!("{pads}net n {{\n  in.Z {route}\n}}\n{others}");
    fabric.assert_routed(&design("~> TILE3/GOAL"), &design(&format!("-> {steps}")));
}

/// The one wire that leads to `RAIL_END` is `RAIL`.
#[rstest]
#[case::end("TILE4/RAIL", "-> TILE2/RAIL -> TILE4/RAIL")]
#[case::only_way_to_the_end("TILE4/RAIL_END", "-> TILE2/RAIL -> TILE4/RAIL_END")]
fn path_leaves_room_for_a_later_gap(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] end: &str,
    #[case] later: &str,
) {
    let nets = |first: &str, second: &str| {
        format!(
            "{PADS}net n {{\n  in.Z {first}\n}}\n\
             net o {{\n  o.Z {second}\n}}\n"
        )
    };
    fabric.assert_routed(
        &nets("~> TILE3/GOAL", &format!("~> {end}")),
        &nets("-> TILE1/EAST -> TILE2/EAST -> TILE3/GOAL", later),
    );
}

#[rstest]
fn path_agrees_with_the_bits_that_are_set(#[values(COLUMN, ROW)] fabric: Names) {
    let design = |steps: &str| {
        let net = net(&format!("  in.Z {steps} TILE1/MEET"));
        format!("{net}TILE1.CLOCK.GATED\n")
    };
    let after = design("-> TILE1/TWIN0 -> TWIN1 ->").replace("-> TILE1/MEET", "-> MEET");
    fabric.assert_routed(&design("~>"), &after);
}

#[rstest]
#[case::driven_end(
    "GOAL",
    "net o {\n  o.Z -> TILE2/TWIN0 -> RAIL -> TILE3/GOAL\n}",
    "PIP TILE3/RAIL -> GOAL of net 'o' already drives wire TILE3/GOAL"
)]
#[case::needed_wire(
    "EAST",
    "net o {\n  o.Z ~> TILE2/EAST\n}",
    "net 'o' needs wire TILE2/EAST"
)]
#[case::reserved_wire(
    "EAST",
    "reserve TILE2..TILE2",
    "wire TILE2/WEST is reserved on line 10"
)]
#[case::used_site("MIX_I1", "inst x = MIX(MIX1) {\n}", "site MIX1 already holds 'x'")]
#[case::reserved_site("MIX_I1", "reserve MIX1", "site MIX1 is reserved on line 10")]
#[case::other_bits(
    "FAR_END",
    "inst x = MIX(MIX1) {\n  CLOCK: RISING\n}",
    "PIP TILE1/TWIN0 -> SIDE disagrees with a bit that is already set"
)]
fn gap_without_a_free_path(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] to: &str,
    #[case] others: &str,
    #[case] obstacle: &str,
) {
    let pads = match others.starts_with("net") {
        true => PADS.to_owned(),
        false => PADS.replace("PAD2", "PAD4"),
    };
    let design = format!("{pads}net n {{\n  in.Z ~> TILE3/{to}\n}}\n{others}\n");
    let fault = format!(
        "line 8: no free path leads from in.Z to TILE3/{to}. The shortest path stops because \
         {obstacle}. `route` moves no net, so make room or write the steps"
    );
    fabric.assert_fault(&design, &fault, &["no-path"]);
}

const NOT_SEARCHED: &str = "PIPs that need features in other tiles are not searched. Write the \
                            steps, or choose another end";

#[rstest]
#[case::no_pip("TILE1/MIX_I0")]
#[case::undocumented_pip("LAST/GOAL")]
fn gap_without_a_path(#[values(COLUMN, ROW)] fabric: Names, #[case] to: &str) {
    let fault = format!("line 8: no path leads from in.Z to {to}. {NOT_SEARCHED}");
    let design = net(&format!("  in.Z ~> {to}"));
    fabric.assert_fault(&design, &fault, &["no-path"]);
}

#[rstest]
fn pip_that_needs_other_tiles_is_not_searched() {
    let design = SOURCE_FIRST.design(
        "macro m<a> {\n  inst a = MIX(MIX_SITE) {\n  }\n  \
         port clk = TILE/SPINE {\n    TILE/SPINE ~> TILE/CLK\n  }\n}\n",
    );
    let error = SOURCE_FIRST.routed(&design, &every_net()).unwrap_err();
    let fault = format!("line 7: no path leads from X0Y0/SPINE to X0Y0/CLK. {NOT_SEARCHED}");
    assert_eq!((error.to_string(), codes(&error)), (fault, vec!["no-path"]));
}

#[rstest]
fn every_gap_without_a_path_is_listed(#[values(COLUMN, ROW)] fabric: Names) {
    let design = net("  in.Z ~> TILE1/MIX_I0\n  in.Z ~> TILE2/GOAL\n  \
         in.Z ~> LAST/GOAL");
    let fault = |line, to| format!("line {line}: no path leads from in.Z to {to}. {NOT_SEARCHED}");
    let faults = [fault(8, "TILE1/MIX_I0"), fault(10, "LAST/GOAL")].join("\n");
    fabric.assert_fault(&design, &faults, &["no-path", "no-path"]);
}

#[rstest]
fn other_faults_come_before_the_gaps(#[values(COLUMN, ROW)] fabric: Names) {
    let design = format!("{}net \"empty\" {{\n}}\n", net("  in.Z ~> TILE2/GOAL"));
    let fault = "line 10: net 'empty' has 0 drivers. Give it one outpin, or make it a constant net";
    fabric.assert_fault(&design, fault, &["not-one-driver"]);
}

const OVER_RAIL: &str = "TILE1/RAIL -> TILE3/GOAL";
const OVER_EAST: &str = "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL";
const OVER_FAR: &str = "TILE1/SIDE -> SIDE_END -> FAR -> TILE3/GOAL";

/// Two copies side by side cannot share `RAIL`, and `EAST` of the second is `WEST -> EAST` of
/// the first.
#[rstest]
#[case::not_placed("", OVER_RAIL)]
#[case::where_it_is_written("inst u = m(PAD1)\n", OVER_RAIL)]
#[case::one_tile_on("inst u = m(PAD2)\n", OVER_RAIL)]
#[case::both("inst u = m([PAD1, PAD2])\n", OVER_FAR)]
#[case::beside_a_net_at_the_copy(
    "inst u = m(PAD2)\ninst x = PAD(PAD3) {\n}\n\
     net x {\n  x.Z -> TILE3/TWIN0 -> RAIL\n}\n",
    OVER_EAST
)]
#[case::beside_a_net_that_is_not_at_the_copy(
    "inst u = m(PAD2)\ninst x = PAD(PAD1) {\n}\n\
     net x {\n  x.Z -> TILE1/TWIN0 -> EAST\n}\n",
    OVER_RAIL
)]
#[case::reserved_at_the_copy("inst u = m(PAD2)\nreserve TILE1/RAIL\n", OVER_EAST)]
#[case::inside_another_macro(
    "macro outer<b> {\n  inst b = MIX(MIX2) {\n  }\n  \
     inst i = m(PAD2)\n}\ninst v = outer([MIX1, MIX2])\n",
    OVER_FAR
)]
fn gap_of_a_macro_is_filled_where_it_is_written(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] places: &str,
    #[case] steps: &str,
) {
    let design = |link, to| format!("{}{places}", sender(link, to));
    fabric.assert_routed(&design("~>", "TILE3/GOAL"), &design("->", steps));
}

#[rstest]
#[case::wires_that_do_not_join(
    "TILE1/TAP -> MIX1(I -> O) ~> TILE2/MIX_I1",
    "inst u = m(PAD2)\n",
    "MIX1 O",
    "TILE2/MIX_I1",
    "'u', because the wires do not join",
    "inst u on line 10"
)]
#[case::undocumented_pip(
    "~> TILE3/GOAL",
    "inst u = m([PAD1, PAD3])\n",
    "a.Z",
    "TILE3/GOAL",
    "'u[1]', because PIP LAST/RAIL -> GOAL is undocumented or needs features in other tiles",
    "inst u[1] on line 10"
)]
#[case::driven_wire(
    "~> TILE2/GOAL",
    "inst u = m(PAD2)\ninst x = PAD(PAD1) {\n}\n\
     net x {\n  x.Z -> TILE1/TWIN0 -> RAIL -> TILE3/GOAL\n}\n",
    "a.Z",
    "TILE2/GOAL",
    "'u', because PIP TILE3/RAIL -> GOAL of net 'x' already drives wire TILE3/GOAL",
    "inst u on line 10"
)]
#[case::reserved_wire(
    "~> TILE2/GOAL",
    "inst u = m(PAD3)\nreserve TILE4..TILE4\n",
    "a.Z",
    "TILE2/GOAL",
    "'u', because wire TILE4/GOAL is reserved on line 11",
    "inst u on line 10"
)]
#[case::one_wire_for_two_copies(
    "~> TILE2/RAIL",
    "inst u = m([PAD1, PAD2])\n",
    "a.Z",
    "TILE2/RAIL",
    "'u[1]', because net 'u[0]/n' needs wire TILE3/RAIL",
    "inst u[1] on line 10"
)]
#[case::only_path_clashes(
    "~> TILE3/MAZE",
    "inst u = m([PAD1, PAD2])\nreserve TILE1..TILE1 except [TWIN0, TWIN1, LANE0]\n",
    "a.Z",
    "TILE3/MAZE",
    "'u[1]', because two parts need the same wire or bit",
    "inst u[1] on line 10"
)]
#[case::many_paths_that_all_clash(
    "~> TILE3/MAZE",
    "inst u = m([PAD1, PAD2])\n",
    "a.Z",
    "TILE3/MAZE",
    "'u[1]', because two parts need the same wire or bit (as on each of the first 1000 paths)",
    "inst u[1] on line 10"
)]
fn gap_of_a_macro_that_a_copy_blocks(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] route: &str,
    #[case] places: &str,
    #[case] from: &str,
    #[case] to: &str,
    #[case] reason: &str,
    #[case] via: &str,
) {
    let source = sender("", "").replace("a.Z   #", &format!("a.Z {route} #"));
    let route = if route.starts_with('~') { "" } else { "-> " };
    let source = source.replace("a.Z TILE1", &format!("a.Z {route}TILE1"));
    let fault = format!(
        "line 7 (via {via}): no path from {from} to {to} is free in every copy. The best path \
         for the others stops in copy {reason}. Place the copy elsewhere, or write the steps"
    );
    fabric.assert_fault(&format!("{source}{places}"), &fault, &["no-path-in-copy"]);
}

#[rstest]
fn pip_that_a_copy_does_not_have(#[values(COLUMN, ROW)] fabric: Names) {
    let design = "\
macro m<a> {
  inst a = MIX(MIX2) {
  }
  port p = TILE3/TWIN0 {
    TILE3/TWIN0 ~> TILE3/TAP_OUT
  }
}
inst u = m(MIX4)
inst in = PAD(PAD1) {
}
net n {
  in.Z ~> u.p
}
";
    let fault = "line 7 (via inst u on line 10): no path from TILE3/TWIN0 to TILE3/TAP_OUT is \
                 free in every copy. The best path for the others stops in copy 'u', because the \
                 device has nothing like PIP TILE3/TWIN0 -> TAP. Place the copy elsewhere, or \
                 write the steps\n\
                 line 14: no path leads from in.Z to u.p. NOT_SEARCHED";
    let fault = fault.replace("NOT_SEARCHED", NOT_SEARCHED);
    fabric.assert_fault(design, &fault, &["no-path-in-copy", "no-path"]);
}

#[rstest]
#[case::whole_gap(
    "~> u[*].ci # all",
    &[
        "in.Z -> TILE4/RAIL -> u[0].ci # all",
        "TILE2/RAIL -> u[1].ci",
        "TILE3/RAIL -> u[2].ci",
    ]
)]
#[case::after_a_wire(
    "-> TILE4/TWIN0 -> RAIL ~> u[*].ci # all",
    &[
        "in.Z -> TILE4/TWIN0 -> RAIL -> u[0].ci # all",
        "TILE4/RAIL -> u[1].ci",
        "TILE4/RAIL -> u[2].ci",
    ]
)]
fn gap_to_every_copy_becomes_one_route_for_each(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] route: &str,
    #[case] routes: &[&str],
) {
    let design = |routes: &str| {
        format!(
            "{LINK}inst u = link([PAD1, PAD2, PAD3])\ninst in = PAD(PAD4) {{\n}}\n\
             net all {{\n  # to each\n  {routes}\n}}\n"
        )
    };
    let before = design(&format!("in.Z {route}"));
    fabric.assert_routed(&before, &design(&routes.join("\n  ")));
}

/// The net to the first `ci` comes before the chain.
fn chained(before_the_chain: &str, first: &str, chain: &str) -> String {
    format!(
        "{LINK}inst u = link([PAD1, PAD2, PAD3])\ninst in = PAD(PAD4) {{\n}}\n\
         net first {{\n  in.Z {first} u[0].ci\n}}\n\
         {before_the_chain}chain u.co -> u.ci # links\n{chain}"
    )
}

#[rstest]
#[case::new_nets(
    "",
    "",
    "net u[0].co {\n  u[0].co -> TILE1/EAST -> u[1].ci\n}\n\
     net u[1].co {\n  u[1].co -> TILE2/EAST -> u[2].ci\n}\n"
)]
#[case::net_that_has_a_port(
    "net mine {\n  u[0].co -> TILE1/TWIN0 # mine\n}\n",
    "net mine {\n  u[0].co -> TILE1/TWIN0 # mine\n  \
     TILE1/TWIN0 -> EAST -> u[1].ci\n}\n",
    "net u[1].co {\n  u[1].co -> TILE2/EAST -> u[2].ci\n}\n"
)]
#[case::name_that_a_net_has(
    "net u[1].co = 1'b0 {\n}\n",
    "net u[1].co = 1'b0 {\n}\n",
    "net u[0].co {\n  u[0].co -> TILE1/EAST -> u[1].ci\n}\n\
     net u[1].co.2 {\n  u[1].co -> TILE2/EAST -> u[2].ci\n}\n"
)]
fn open_chain_gets_a_net_for_each_pair(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] before: &str,
    #[case] after: &str,
    #[case] nets: &str,
) {
    fabric.assert_routed(
        &chained(before, "~>", ""),
        &chained(after, "-> TILE4/RAIL ->", nets),
    );
}

/// A net on one line has one path, so `route` writes a block with a path for each end.
#[rstest]
#[case::list(
    "net all = in.Z ~> [u[0].ci, u[2].ci] # all",
    "net all { # all\n  in.Z -> TILE4/RAIL -> u[0].ci\n  TILE3/RAIL -> u[2].ci\n}",
    "u[1].ci"
)]
#[case::one_end(
    "net all = in.Z ~> [u[1].ci] # one",
    "net all = in.Z -> TILE4/RAIL -> u[1].ci # one",
    "[u[0].ci, u[2].ci]"
)]
fn net_on_one_line_gets_a_path_for_each_end(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] before: &str,
    #[case] after: &str,
    #[case] unused: &str,
) {
    let around = |net: &str| {
        format!(
            "{LINK}inst u = link([PAD1, PAD2, PAD3])\ninst in = PAD(PAD4)\n\
             inst rest = MIX(MIX1)\n{net}\nnet rest = rest.O ~> {unused}\n"
        )
    };
    let found = fabric.routed(&fabric.design(&around(before)), &only(&["all"]));
    let found = found.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(found.to_string(), fabric.design(&around(after)).to_string());
}

#[rstest]
fn two_chains_from_one_port_get_one_net(#[values(COLUMN, ROW)] fabric: Names) {
    let maze = "  port cj = TILE1/MAZE as j {\n  }\n}\n";
    let source = format!("{}{maze}", LINK.strip_suffix("}\n").unwrap());
    let design = |net: &str, first: [&str; 2]| {
        format!(
            "{source}inst u = link([PAD2, PAD3])\ninst in = PAD(PAD1) {{\n}}\n\
             net first {{\n  in.Z {} u[0].ci\n  \
             {} u[0].cj\n}}\n\
             chain u.co -> u.ci\n{net}chain u.co -> u.cj\n",
            first[0], first[1]
        )
    };
    fabric.assert_routed(
        &design("", ["~>", "in.Z ~>"]),
        &design(
            "net u[0].co {\n  u[0].co -> TILE2/EAST -> u[1].ci\n  \
             TILE2/TWIN0 -> LANE0 -> u[1].cj\n}\n",
            ["-> TILE1/RAIL ->", "TILE1/TWIN0 -> LANE0 ->"],
        ),
    );
}

#[rstest]
fn open_chain_in_a_macro_gets_its_net_there(#[values(COLUMN, ROW)] fabric: Names) {
    let design = |net: &str, link: &str, first: &str| {
        format!(
            "{LINK}macro pair<b> {{\n  inst b = MIX(MIX1) {{\n  }}\n  \
             inst u = link([PAD1, PAD2])\n  chain u.co -> u.ci\n{net}  \
             port ci = TILE1/WEST {{\n    \
             TILE1/WEST {link} u[0].ci\n  }}\n}}\n\
             inst v = pair(MIX2)\ninst in = PAD(PAD1) {{\n}}\n\
             net first {{\n  in.Z {first} v.ci\n}}\n"
        )
    };
    let net = "  net u[0].co {\n    \
               u[0].co -> TILE1/RAIL -> u[1].ci\n  }\n";
    fabric.assert_routed(
        &design("", "~>", "~>"),
        &design(net, "->", "-> TILE1/EAST ->"),
    );
}

const TWO_NETS: &str = "net n {\n  in.Z ~> TILE1/SIDE\n}\n\
                        net o {\n  o.Z ~> TILE2/RAIL\n}\n";

#[rstest]
#[case::name(&["o"], false, true)]
#[case::pattern(&["*o*"], false, true)]
#[case::pattern_for_every_net(&["*"], true, true)]
#[case::two_names(&["n", "o"], true, true)]
#[case::start_of_a_name(&["n*"], true, false)]
fn only_the_named_nets_are_filled(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] nets: &[&str],
    #[case] first: bool,
    #[case] second: bool,
) {
    let design = fabric.design(&format!("{PADS}{TWO_NETS}"));
    let found = fabric.routed(&design, &only(nets));
    let found = found.unwrap_or_else(|error| panic!("{error}")).to_string();
    let gaps = [(first, "n", "TILE1/SIDE"), (second, "o", "TILE2/RAIL")];
    for (is_filled, net, to) in gaps {
        let from = if net == "n" { "in" } else { "o" };
        let gap = fabric.fill(&format!("{from}.Z ~> {to}"));
        assert_eq!(found.contains(&gap), !is_filled, "{found}");
    }
}

#[rstest]
fn pattern_without_a_net(#[values(COLUMN, ROW)] fabric: Names) {
    let design = fabric.design(&format!("{PADS}{TWO_NETS}"));
    let error = fabric.routed(&design, &only(&["o", "x*"])).unwrap_err();
    assert_eq!(
        (error.to_string().as_str(), codes(&error)),
        (
            "no net is called 'x*'. Correct the name, or put `*` for any text",
            vec!["unknown-net"]
        )
    );
}

/// A macro, a net and a reserved site that the main file uses.
const CLOSED_LIBRARY: &str = "\
reserve PAD4
macro m<a> {
  inst a = PAD(PAD1) {
  }
  net n {
    a.Z -> TILE1/TWIN0 # sent
  }
}
inst i = MIX(MIX4) {
}
net kept {
  i.O -> TILE4/TAP_OUT
}
";

#[rstest]
#[case::without_a_prefix("", "")]
#[case::with_a_prefix(" as \"lib\"", "lib/")]
fn route_changes_the_main_file_only(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] alias: &str,
    #[case] prefix: &str,
) {
    let main = |import: &str, first: &str, net: &str| {
        format!(
            "# top\n{import}{LINK}inst u = link([PAD1, PAD2]) # two\n\
             inst v = {prefix}m(PAD3)\ninst in = PAD(PAD4) {{\n}}\n\
             net first {{\n  # far\n  in.Z {first} u[0].ci # here\n}}\n\
             chain u.co -> u.ci\n{net}"
        )
    };
    let import = format!("import \"library.fasmpp\"{alias} # cells\n");
    let net = "net u[0].co {\n  \
               u[0].co -> TILE1/EAST -> u[1].ci\n}\n";
    let (before, after) = (
        main(&import, "~>", ""),
        main(&import, "-> TILE4/RAIL ->", net),
    );
    let folder = tempfile::tempdir().unwrap();
    let files = [
        ("top.fasmpp", before.as_str()),
        ("library.fasmpp", CLOSED_LIBRARY),
    ];
    let path = fabric.write_files(folder.path(), &files);
    let route_file = || {
        let routed = fabric.routed(&load_design(&path).unwrap(), &every_net());
        routed.unwrap_or_else(|error| panic!("{error}")).to_string()
    };
    let text = route_file();
    assert_eq!(text, fabric.design(&after).to_string());
    fs::write(&path, &text).unwrap();
    assert_eq!(route_file(), text);

    let library = CLOSED_LIBRARY.replace("reserve PAD4\n", "");
    let library = library.replace("macro m", &format!("macro {prefix}m"));
    let inlined = fabric.design(&main(&library, "-> TILE4/RAIL ->", net));
    let [of_files, of_one_text] = [load_design(&path).unwrap(), inlined]
        .map(|design| compile(&design, &fabric.device()).unwrap_or_else(|error| panic!("{error}")));
    assert_eq!(
        fasm::to_canonical_text(&of_files),
        fasm::to_canonical_text(&of_one_text)
    );
}

#[rstest]
fn gap_to_every_copy_that_an_imported_file_places(#[values(COLUMN, ROW)] fabric: Names) {
    let copies = format!("{LINK}inst u = link([PAD1, PAD2])\n");
    let main = |routes: &str| {
        format!(
            "import \"library.fasmpp\" as lib\ninst in = PAD(PAD4) {{\n}}\n\
             net all {{\n  {routes}\n}}\n"
        )
    };
    let before = main("in.Z ~> lib/u[*].ci");
    let after = main(
        "in.Z -> TILE4/RAIL -> lib/u[0].ci\n  \
         TILE2/RAIL -> lib/u[1].ci",
    );
    let folder = tempfile::tempdir().unwrap();
    let files = [
        ("top.fasmpp", before.as_str()),
        ("library.fasmpp", copies.as_str()),
    ];
    let path = fabric.write_files(folder.path(), &files);
    let routed = fabric.routed(&load_design(&path).unwrap(), &every_net());
    let routed = routed.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(routed.to_string(), fabric.design(&after).to_string());
}

const OPEN_IN_LIBRARY: &str = "`route` changes the main file only, so what is open here stays \
                               open. Run `route` on this file first";

#[rstest]
#[case::net(&net("  in.Z ~> TILE3/GOAL"), "", 8)]
#[case::pin(&net("  outpin in.Z\n  inpin o.D"), "", 9)]
#[case::macro_with_a_copy(&sender("~>", "TILE3/GOAL"), "inst u = m(PAD2)\n", 7)]
#[case::macro_without_a_copy(&sender("~>", "TILE3/GOAL"), "", 7)]
#[case::chain(&chained("", "-> TILE4/RAIL ->", ""), "", 17)]
fn gap_in_an_imported_file_is_a_fault(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values(every_net(), only(&["top"]))] options: RouteOptions,
    #[case] library: &str,
    #[case] items: &str,
    #[case] line: u32,
) {
    let folder = tempfile::tempdir().unwrap();
    let text = |items: &str| fabric.fill(&format!("fasmpp 2\ndesign d for \"PART\"\n{items}"));
    let main = folder.path().join("top.fasmpp");
    let top = "net top = 1'b0 {\n}\n";
    fs::write(
        &main,
        text(&format!("import \"library.fasmpp\"\n{items}{top}")),
    )
    .unwrap();
    fs::write(folder.path().join("library.fasmpp"), text(library)).unwrap();
    let error = fabric
        .routed(&load_design(&main).unwrap(), &options)
        .unwrap_err();
    let place = folder.path().join("library.fasmpp");
    assert_eq!(
        (error.to_string(), codes(&error)),
        (
            format!("line {line} of {}: {OPEN_IN_LIBRARY}", place.display()),
            vec!["open-in-import"]
        )
    );
}

#[rstest]
fn chain_that_needs_a_net_of_an_imported_file(#[values(COLUMN, ROW)] fabric: Names) {
    let mine = "net mine {\n  u[0].co -> TILE1/TWIN0\n}\n";
    let library = chained(mine, "-> TILE4/RAIL ->", "").replace("chain u.co -> u.ci # links\n", "");
    let files = [
        (
            "top.fasmpp",
            "import \"library.fasmpp\"\nchain u.co -> u.ci\n",
        ),
        ("library.fasmpp", library.as_str()),
    ];
    let folder = tempfile::tempdir().unwrap();
    let main = fabric.write_files(folder.path(), &files);
    let design = load_design(&main).unwrap();
    let error = fabric.routed(&design, &every_net()).unwrap_err();
    let error = (error.to_string(), codes(&error));
    let path = folder.path().join("library.fasmpp");
    let text = fs::read_to_string(&path).unwrap();
    let line = 1 + text.lines().position(|line| line.contains("mine")).unwrap();
    let fault = format!(
        "line 6: the path from `u[0].co` to `u[1].ci` belongs in net \
         'mine' on line {line} of {}, but `route` changes the main file only. Move the `chain` to \
         that file",
        path.display()
    );
    assert_eq!(error, (fault, vec!["chain-into-import"]));
}
