use fasm::{Design, Item, NetStatement, NetStatementKind, Pin};
use fasm_device::{DesignError, RouteOptions, RouteSearch, compile, occupy, route};
use rstest::rstest;

mod common;
use common::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, codes};

/// Lines 2 and 3 of a design.
const PADS: &str = "src = PAD1 {}\no = PAD2 {}\n";

fn every_net() -> RouteOptions {
    RouteOptions::default()
}

fn only(nets: &[&str]) -> RouteOptions {
    RouteOptions {
        nets: nets.iter().map(|&net| net.to_owned()).collect(),
    }
}

/// The net `n` with the paths in `lines` after the pads. The first path is on line 5.
fn net(lines: &str) -> String {
    let paths = lines.replace('\n', ",\n");
    format!("{PADS}n = [\n{paths}\n]\n")
}

impl Names {
    fn routed(&self, design: &Design, options: &RouteOptions) -> Result<Design, DesignError> {
        route(design, &self.device(), options)
    }

    /// `route` turns `before` into `after`, which compiles and has nothing left to fill.
    fn assert_routed(&self, before: &str, after: &str) {
        let found = self.routed(&self.design(before), &every_net());
        let found = found.unwrap_or_else(|error| panic!("{error}"));
        let text = self.written(&found);
        assert_eq!(text, self.written(&self.design(after)));
        self.compiled(&text)
            .unwrap_or_else(|error| panic!("{error}"));
        let written = self.design(&text);
        assert_eq!(self.routed(&written, &every_net()).unwrap(), written);
    }

    fn assert_fault(&self, statements: &str, faults: &str, expected: &[&str]) {
        let error = self
            .routed(&self.design(statements), &every_net())
            .unwrap_err();
        assert_eq!(
            (error.to_string(), codes(&error)),
            (self.fill(faults), expected.to_vec())
        );
    }
}

#[rstest]
#[case::over_a_wire_of_all_tiles("src.Z ~> TILE3/GOAL", "src.Z -> TILE1/RAIL -> TILE3/GOAL")]
#[case::from_a_wire(
    "src.Z -> TILE1/TWIN0\nTILE1/TWIN0 ~> TILE3/GOAL",
    "src.Z -> TILE1/TWIN0\nTILE1/TWIN0 -> RAIL -> TILE3/GOAL"
)]
#[case::through_a_bel(
    "src.Z ~> TILE4/MIX_I1",
    "src.Z -> TILE1/TAP -> MIX1.I -> MIX1.O -> TILE4/MIX_I1"
)]
#[case::before_a_step(
    "src.Z ~> TILE2/EAST -> TILE3/GOAL",
    "src.Z -> TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::after_a_step(
    "src.Z -> TILE1/TWIN0 -> EAST ~> TILE3/EAST",
    "src.Z -> TILE1/TWIN0 -> EAST -> TILE2/EAST -> TILE3/EAST"
)]
#[case::twice_in_one_path(
    "src.Z ~> TILE2/EAST ~> TILE4/GOAL",
    "src.Z -> TILE1/EAST -> TILE2/EAST -> TILE3/EAST -> TILE4/GOAL"
)]
#[case::to_a_wire_of_the_net(
    "src.Z -> TILE1/EAST\nsrc.Z ~> TILE2/WEST",
    "src.Z -> TILE1/EAST\nsrc.Z -> TILE1/EAST -> TILE2/WEST"
)]
#[case::from_the_rest_of_the_net(
    "src.Z ~> TILE3/GOAL\nsrc.Z ~> TILE4/GOAL",
    "src.Z -> TILE1/RAIL -> TILE3/GOAL\nTILE4/RAIL -> GOAL"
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
#[case::through_a_bel("TAP_OUT", "TILE/TAP -> MIX_SITE.I -> MIX_SITE.O -> TILE/TAP_OUT")]
fn gap_within_one_tile(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] to: &str,
    #[case] steps: &str,
) {
    let design = |path: &str| common::program::net(&format!("pad.Z {path}"));
    fabric.assert_routed(
        &design(&format!("~> TILE/{to}")),
        &design(&format!("-> {steps}")),
    );
}

/// `O` of `MIX1` is on one node with `I1` of the tiles after it, so nothing is open between them.
#[rstest]
#[case::pin("n = d.O ~> m.I1", "n = d.O -> m.I1")]
#[case::list("n = d.O ~> [m.I1, e.I1]", "n = [d.O -> m.I1, d.O -> e.I1]")]
#[case::steps_on_the_node("n = d.O ~> TILE1/TAP_OUT ~> m.I1", "n = d.O -> TILE1/TAP_OUT -> m.I1")]
fn gap_between_two_names_of_one_node_is_not_open(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] before: &str,
    #[case] after: &str,
) {
    let around = |net: &str| format!("m = MIX2 {{}}\nd = MIX1 {{}}\ne = MIX3 {{}}\n{net}\n");
    fabric.assert_routed(&around(before), &around(after));
    let [open, joined] = [before, after].map(|net| fabric.compiled(&around(net)).unwrap());
    assert_eq!(open, joined);
}

#[rstest]
fn constant_leaves_a_tie_off() {
    let design = |link| format!("zero = 1'b0 {link} TILE/B\n");
    TWO_TILE.assert_routed(&design("~>"), &design("->"));
}

#[rstest]
fn pin_of_a_constant_net_gets_a_path() {
    let design = |link| format!("i = SLICE_X3Y0 {{}}\nzero = 1'b0 {link} i.A2\n");
    TWO_TILE.assert_routed(&design("~>"), &design("-> TILE/LUT_IN2 ->"));
}

#[rstest]
fn filled_gap_has_the_pips_that_a_search_finds(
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
    let design = fabric.design(&net(&format!("src.Z ~> {to}")));
    let compiled = compile(&fabric.routed(&design, &every_net()).unwrap(), &device).unwrap();
    let text = fasm::to_canonical_text(compiled);
    assert_eq!(text.lines().collect::<Vec<_>>(), lines);
}

/// The path over `RAIL` is the shortest, then the one over `EAST`, then the one over `FAR`.
#[rstest]
#[case::driven_node(
    "x = o.Z -> TILE2/TWIN0 -> RAIL\n",
    "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::node_that_a_later_net_needs(
    "x = [o.Z -> TILE2/TWIN0, TILE2/TWIN0 -> RAIL]\n",
    "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL"
)]
#[case::prohibited_wire("prohibit(TILE4/RAIL)\n", "TILE1/EAST -> TILE2/EAST -> TILE3/GOAL")]
#[case::prohibited_tile(
    "prohibit(region(TILE2, TILE2))\n",
    "TILE1/SIDE -> SIDE_END -> FAR -> TILE3/GOAL"
)]
fn path_goes_around_what_is_taken(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] others: &str,
    #[case] steps: &str,
) {
    let pads = match others.starts_with('x') {
        true => PADS,
        false => "src = PAD1 {}\n",
    };
    let design = |path: &str| format!("{pads}n = src.Z {path}\n{others}");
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
    let nets = |first: &str, second: &str| format!("{PADS}n = src.Z {first}\nx = o.Z {second}\n");
    fabric.assert_routed(
        &nets("~> TILE3/GOAL", &format!("~> {end}")),
        &nets("-> TILE1/EAST -> TILE2/EAST -> TILE3/GOAL", later),
    );
}

#[rstest]
fn path_agrees_with_the_bits_that_are_set(#[values(COLUMN, ROW)] fabric: Names) {
    let design = |path: &str| format!("{}TILE1.CLOCK.GATED\n", net(&format!("src.Z {path}")));
    fabric.assert_routed(
        &design("~> TILE1/MEET"),
        &design("-> TILE1/TWIN0 -> TWIN1 -> MEET"),
    );
}

#[rstest]
#[case::driven_end(
    "GOAL",
    "x = o.Z -> TILE2/TWIN0 -> RAIL -> TILE3/GOAL",
    "PIP TILE3/RAIL -> GOAL of net `x` already drives wire TILE3/GOAL"
)]
#[case::needed_wire("EAST", "x = o.Z ~> TILE2/EAST", "net `x` needs wire TILE2/EAST")]
#[case::prohibited_wire(
    "EAST",
    "prohibit(region(TILE2, TILE2))",
    "wire TILE2/WEST is prohibited on line 7"
)]
#[case::used_bel("MIX_I1", "x = MIX1 {}", "Bel MIX1 already holds `x`")]
#[case::prohibited_bel("MIX_I1", "prohibit(MIX1)", "Bel MIX1 is prohibited on line 7")]
#[case::other_bits(
    "FAR_END",
    "x = MIX1 { CLOCK = RISING }",
    "PIP TILE1/TWIN0 -> SIDE disagrees with a bit that is already set"
)]
fn gap_without_a_free_path(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] to: &str,
    #[case] others: &str,
    #[case] obstacle: &str,
) {
    let gap = net(&format!("src.Z ~> TILE3/{to}"));
    let gap = match others.contains("o.Z") {
        true => gap,
        false => gap.replace("PAD2", "PAD4"),
    };
    let fault = format!(
        "line 5: no free path leads from src.Z to TILE3/{to}. The shortest path stops because \
         {obstacle}. `route` moves no net, so make room or write the steps"
    );
    fabric.assert_fault(&format!("{gap}{others}\n"), &fault, &["no-path"]);
}

const NOT_SEARCHED: &str = "PIPs that need features in other tiles are not searched. Write the \
                            steps, or choose another end";

#[rstest]
#[case::no_pip("TILE1/MIX_I0")]
#[case::undocumented_pip("LAST/GOAL")]
fn gap_without_a_path(#[values(COLUMN, ROW)] fabric: Names, #[case] to: &str) {
    let fault = format!("line 5: no path leads from src.Z to {to}. {NOT_SEARCHED}");
    fabric.assert_fault(&net(&format!("src.Z ~> {to}")), &fault, &["no-path"]);
}

#[rstest]
fn every_gap_without_a_path_is_listed(#[values(COLUMN, ROW)] fabric: Names) {
    let design = net("src.Z ~> TILE1/MIX_I0\nsrc.Z ~> TILE2/GOAL\nsrc.Z ~> LAST/GOAL");
    let fault = |line, to| format!("line {line}: no path leads from src.Z to {to}. {NOT_SEARCHED}");
    let faults = [fault(5, "TILE1/MIX_I0"), fault(7, "LAST/GOAL")].join("\n");
    fabric.assert_fault(&design, &faults, &["no-path", "no-path"]);
}

#[rstest]
fn other_faults_come_before_the_gaps(#[values(COLUMN, ROW)] fabric: Names) {
    let design = format!("{}prohibit(PAD2)\n", net("src.Z ~> LAST/GOAL"));
    let fault = "line 3: cell `o` uses Bel PAD2, which is prohibited on line 7. Choose another \
                 Bel, or change the `prohibit`";
    fabric.assert_fault(&design, fault, &["prohibited-site"]);
}

/// Lines 2 to 5 of a design. A call has a gap of its own to a wire of its tile.
const LINK: &str = "\
macro link(at: Bel) {
  pad = at {}
  pad.Z ~> WIRE
}
";

#[rstest]
fn gap_of_a_macro_is_filled_for_each_call(#[values(COLUMN, ROW)] fabric: Names) {
    let link = LINK.replace("WIRE", "loc(at)/MEET");
    let path = |tile| format!("TILE{tile}/TWIN0 -> MEET");
    fabric.assert_routed(
        &format!("{link}u = link(PAD1)\nv = link(PAD2)\n"),
        &format!(
            "u.pad = PAD1 {{}}\nu.pad.Z -> {}\nv.pad = PAD2 {{}}\nv.pad.Z -> {}\n",
            path(1),
            path(2)
        ),
    );
}

#[rstest]
fn gap_of_a_macro_without_a_path_names_the_call(#[values(COLUMN, ROW)] fabric: Names) {
    let fault = format!(
        "line 4 (via u = link(...) on line 6): no path leads from u.pad.Z to LAST/GOAL. \
         {NOT_SEARCHED}"
    );
    let design = format!("{}u = link(PAD1)\n", LINK.replace("WIRE", "LAST/GOAL"));
    fabric.assert_fault(&design, &fault, &["no-path"]);
}

const TWO_NETS: &str = "n = src.Z ~> TILE1/SIDE\nx = o.Z ~> TILE2/RAIL\n";

#[rstest]
#[case::name(&["x"], false, true)]
#[case::pattern(&["*x*"], false, true)]
#[case::pattern_for_every_net(&["*"], true, true)]
#[case::two_names(&["n", "x"], true, true)]
#[case::start_of_a_name(&["n*"], true, false)]
fn only_the_named_nets_are_filled(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] nets: &[&str],
    #[case] first: bool,
    #[case] second: bool,
) {
    let design = fabric.design(&format!("{PADS}{TWO_NETS}"));
    let found = fabric.routed(&design, &only(nets));
    let found = found.unwrap_or_else(|error| panic!("{error}"));
    let text = fabric.written(&found);
    let gaps = [
        (first, "src.Z ~> TILE1/SIDE"),
        (second, "o.Z ~> TILE2/RAIL"),
    ];
    for (is_filled, gap) in gaps {
        assert_eq!(text.contains(&fabric.fill(gap)), !is_filled, "{text}");
    }
}

#[rstest]
fn pattern_without_a_net(#[values(COLUMN, ROW)] fabric: Names) {
    let design = fabric.design(&format!("{PADS}{TWO_NETS}"));
    let error = fabric.routed(&design, &only(&["x", "y*"])).unwrap_err();
    assert_eq!(
        (error.to_string().as_str(), codes(&error)),
        (
            "no net is called `y*`. Correct the name, or put `*` for any text",
            vec!["unknown-net"]
        )
    );
}

/// A design made in code can have a net that lists only its pins.
#[rstest]
fn net_of_pins_alone_has_a_gap_to_each_sink(#[values(COLUMN, ROW)] fabric: Names) {
    let path = fabric.design(&format!("{PADS}mix = MIX2 {{}}\nn = src.Z ~> mix.I0\n"));
    let mut pins = path.clone();
    let Some(Item::Net(net)) = pins.items.last_mut() else {
        panic!("{path:?}")
    };
    let pin = |instance: &str, name: &str| Pin {
        instance: instance.to_owned(),
        name: name.to_owned(),
    };
    let kinds = [
        NetStatementKind::Outpin(pin("src", "Z")),
        NetStatementKind::Inpin(pin("mix", "I0")),
    ];
    let statements = kinds.map(|kind| NetStatement {
        kind: Some(kind),
        comment: None,
        span: None,
    });
    net.statements = statements.into();
    let error = compile(&pins, &fabric.device()).unwrap_err();
    assert_eq!(codes(&error), ["open-gap"]);
    let [pins, path] = [pins, path].map(|design| fabric.routed(&design, &every_net()).unwrap());
    assert_eq!(fabric.written(&pins), fabric.written(&path));
}
