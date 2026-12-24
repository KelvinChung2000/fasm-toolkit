use fasmpp::{Instance, Pin, Span};
use fasmpp_elaborate::Fault;
use himbaechel_device::{Device, SiteId, WireId};
use std::collections::HashMap;

/// A part of a design and the statement that it came from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placed<'a, T> {
    pub(crate) part: T,
    pub(crate) span: Option<&'a Span>,
}

/// The sites of the instances of a design.
#[derive(Debug, Default)]
pub(crate) struct Placement<'a>(HashMap<&'a str, SiteId>);

impl<'a> Placement<'a> {
    /// Returns whether another instance has the same name.
    pub(crate) fn add(&mut self, instance: &'a Instance, site: SiteId) -> bool {
        self.0.insert(&instance.name, site).is_some()
    }

    pub(crate) fn site(&self, instance: &str) -> Option<SiteId> {
        self.0.get(instance).copied()
    }

    pub(crate) fn pin(&self, pin: &Pin, device: &Device) -> Result<WireId, Box<Fault>> {
        let Some(site) = self.site(&pin.instance) else {
            return Err(Fault::UnknownInstance {
                name: pin.instance.clone(),
            }
            .into());
        };
        Ok(device.pin(site, &pin.name)?)
    }
}
