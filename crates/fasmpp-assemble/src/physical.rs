use crate::compile::check_nets;
use crate::prepare::prepared;
use crate::route_writer::routes;
use crate::settings::Settings;
use fasm::Line;
use fasmpp::{
    Design, Header, Instance, InstanceStatement, Item, Net, NetStatement, NetStatementKind, Pin,
};
use fasmpp_elaborate::DesignError;
use himbaechel_device::{Constant, Device, PipId, SiteId};

/// A cell on its site. `lines` are the features that it sets, by their names in the site, as
/// [`Device::find_site_feature`] gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalCell {
    pub name: String,
    pub site: SiteId,
    pub lines: Vec<Line>,
}

/// What drives a [`PhysicalNet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetDriver {
    /// An output pin of a cell.
    Pin(Pin),
    /// The tie-offs of a constant.
    Constant(Constant),
}

/// A routed net. Its pins name their cells, and its PIPs can be in any order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalNet {
    pub name: String,
    pub driver: NetDriver,
    pub sinks: Vec<Pin>,
    pub pips: Vec<PipId>,
}

/// A placed and routed design, as a place-and-route tool has it.
#[derive(Debug, Clone)]
pub struct PhysicalNetlist {
    pub header: Header,
    pub cells: Vec<PhysicalCell>,
    pub nets: Vec<PhysicalNet>,
    /// Lines of FASM that belong to no cell, with the full names of their features.
    pub lines: Vec<Line>,
}

fn instance(
    name: String,
    site: SiteId,
    statements: Vec<InstanceStatement>,
    device: &Device,
) -> Item {
    Item::Instance(Instance {
        name,
        kind: device.site_type(site).to_owned(),
        site: device.site_name(site).to_owned(),
        statements,
        span: None,
    })
}

fn plain_items(lines: Vec<Line>) -> impl Iterator<Item = Item> {
    lines.into_iter().map(|line| Item::Line(line.into()))
}

/// `nets` as routes. A net on the node of its driver alone has no route, and names the driver.
/// Fails if they, or the lines in `design`, have a fault.
fn routed_nets(
    nets: &[PhysicalNet],
    design: &Design,
    device: &Device,
) -> Result<Vec<Net>, DesignError> {
    let checked = check_nets(design, nets, device, drop)?;
    let net = |(net, routed): (&PhysicalNet, _)| {
        let routes = routes(device, routed, &checked.placement);
        let (constant, outpin) = match (&net.driver, routes.is_empty()) {
            (_, false) => (None, None),
            (NetDriver::Pin(pin), true) => (None, Some(NetStatementKind::Outpin(pin.clone()))),
            (NetDriver::Constant(constant), true) => (Some(*constant), None),
        };
        let statements = (routes.into_iter().map(NetStatementKind::Route)).chain(outpin);
        Net {
            name: net.name.clone(),
            constant,
            statements: statements
                .map(|kind| NetStatement { kind, span: None })
                .collect(),
            span: None,
        }
    };
    Ok(nets.iter().zip(&checked.nets).map(net).collect())
}

/// The flat design of `netlist`. A line of a cell becomes a setting if exactly one says the
/// same. [`write_design`](fasmpp_elaborate::write_design) gives the text.
///
/// Fails if [`compile`](crate::compile) refuses the design. `device` must have given each
/// [`SiteId`] and [`PipId`].
pub fn assemble(netlist: PhysicalNetlist, device: &Device) -> Result<Design, DesignError> {
    let PhysicalNetlist {
        header,
        cells,
        nets,
        lines,
    } = netlist;
    let as_lines = |cell: &PhysicalCell| {
        let lines = cell.lines.iter().cloned();
        let statements = lines.map(|line| InstanceStatement::Line(line.into()));
        instance(cell.name.clone(), cell.site, statements.collect(), device)
    };
    let mut design = Design {
        header: Some(header),
        items: (cells.iter().map(as_lines))
            .chain(plain_items(lines.clone()))
            .collect(),
        ..Design::default()
    };
    let nets = routed_nets(&nets, prepared(&design, device)?.as_ref(), device)?;
    let settings = Settings::new(device, &lines, &cells);
    let as_settings = |cell: PhysicalCell| {
        let statements = settings.statements(cell.site, cell.lines);
        instance(cell.name, cell.site, statements, device)
    };
    design.items = (cells.into_iter().map(as_settings))
        .chain(plain_items(lines))
        .chain(nets.into_iter().map(Item::Net))
        .collect();
    Ok(design)
}
