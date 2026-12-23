use crate::fault::{Faults, Sources, settled};
use crate::placement::Placement;
use crate::{DesignError, Device, Fault};
use fasm::{
    Design, Hop, Item, Link, Net, NetStatement, NetStatementKind, Pin, Route, RouteStart, Step,
    Version,
};
use std::borrow::Cow;

/// `design` where each pin that a net only names is a path with a gap. Every tool that needs
/// a design starts here.
///
/// Fails if `device` does not serve the part of the design.
pub(crate) fn prepared<'a>(
    design: &'a Design,
    device: &Device,
) -> Result<Cow<'a, Design>, DesignError> {
    let mut faults = Faults::new(Sources::of(design));
    check_part(design, device, &mut faults);
    settled(faults.found)?;
    let has_open_pins = |item: &Item| matches!(item, Item::Net(net) if pin_driver(net).is_some());
    if design.version() == Version::V1 || !design.items.iter().any(has_open_pins) {
        return Ok(Cow::Borrowed(design));
    }
    let mut placement = Placement::default();
    for item in &design.items {
        if let Item::Instance(instance) = item
            && let Ok(site) = device.site(&instance.site)
        {
            placement.add(instance, site);
        }
    }
    let items = design.items.iter().map(|item| match item {
        Item::Net(net) => Item::Net(with_gaps(net, &placement, device)),
        _ => item.clone(),
    });
    Ok(Cow::Owned(Design {
        items: items.collect(),
        ..design.clone()
    }))
}

fn check_part(design: &Design, device: &Device, faults: &mut Faults<'_>) {
    if let Some(header) = &design.header
        && let Some(fault) = wrong_part(&header.part, device)
    {
        faults.report(fault, header.span.as_ref());
    }
}

/// The fault of a design for `part`, unless `device` serves it.
pub(crate) fn wrong_part(part: &str, device: &Device) -> Option<Fault> {
    let parts = device.parts();
    (!parts.iter().any(|known| known == part)).then(|| Fault::WrongPart {
        design: part.to_owned(),
        parts: parts.to_vec(),
    })
}

/// The driver of a net that has pins to reach, but no `pip` and no path. `None` if the
/// statements do not give the net one driver.
fn pin_driver(net: &Net) -> Option<RouteStart> {
    let mut driver = net.constant.map(RouteStart::Constant);
    let mut has_sink = false;
    for statement in &net.statements {
        match &statement.kind {
            None => {}
            Some(NetStatementKind::Pip(_) | NetStatementKind::Route(_)) => return None,
            Some(NetStatementKind::Inpin(_)) => has_sink = true,
            Some(NetStatementKind::Outpin(pin)) => {
                let named = RouteStart::Pin(pin.clone());
                let other = driver.replace(named.clone());
                if other.is_some_and(|other| other != named) {
                    return None;
                }
            }
        }
    }
    driver.filter(|_| has_sink)
}

/// `net` with `DRIVER ~> PIN` for each pin on another node than its driver. A pin whose instance
/// or name is a fault stays.
fn with_gaps(net: &Net, placement: &Placement<'_>, device: &Device) -> Net {
    let Some(driver) = pin_driver(net) else {
        return net.clone();
    };
    let node = |pin: &Pin| Some(device.node(placement.pin(pin, device).ok()?));
    let needs_path = |sink: &Pin| match &driver {
        RouteStart::Pin(pin) => {
            (node(pin).zip(node(sink))).is_some_and(|(driver, sink)| driver != sink)
        }
        RouteStart::Constant(_) | RouteStart::Wire(_) => node(sink).is_some(),
    };
    let statements = net
        .statements
        .iter()
        .map(|statement| match &statement.kind {
            Some(NetStatementKind::Inpin(sink)) if needs_path(sink) => {
                let hop = Hop {
                    link: Link::Gap,
                    step: Step::Pin(sink.clone()),
                };
                let route = Route {
                    start: driver.clone(),
                    hops: vec![hop],
                };
                NetStatement {
                    kind: Some(NetStatementKind::Route(route)),
                    ..statement.clone()
                }
            }
            _ => statement.clone(),
        });
    Net {
        statements: statements.collect(),
        ..net.clone()
    }
}
