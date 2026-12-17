use std::fmt::Write;

pub(crate) const CLOCK_TILE_PREFIXES: [&str; 2] = ["CLK_", "HCLK_"];

#[derive(Clone, Copy)]
enum Axes {
    X,
    Y,
    XY,
}

#[derive(Clone, Copy)]
pub(crate) struct SiteScope {
    prefix: &'static str,
    axes: Axes,
    rows: i64,
}

impl SiteScope {
    const fn new(prefix: &'static str, axes: Axes) -> Self {
        Self {
            prefix,
            axes,
            rows: 2,
        }
    }

    const fn rows(self, rows: i64) -> Self {
        Self { rows, ..self }
    }

    pub(crate) fn prefix(self, x: i64, y: i64) -> String {
        let (x, y) = (x.rem_euclid(2), y.rem_euclid(self.rows));
        let mut prefix = self.prefix.to_owned();
        match self.axes {
            Axes::X => write!(prefix, "{x}"),
            Axes::Y => write!(prefix, "{y}"),
            Axes::XY => write!(prefix, "{x}Y{y}"),
        }
        .expect("a String accepts every write");
        prefix
    }
}

pub(crate) fn site_scope(site_type: &str) -> Option<SiteScope> {
    Some(match site_type {
        "SLICEL" => SiteScope::new("SLICEL_X", Axes::X),
        "SLICEM" => SiteScope::new("SLICEM_X", Axes::X),
        "IOB33" | "IOB33M" | "IOB33S" => SiteScope::new("IOB_Y", Axes::Y),
        "IDELAYE2" => SiteScope::new("IDELAY_Y", Axes::Y),
        "ILOGICE3" => SiteScope::new("ILOGIC_Y", Axes::Y),
        "OLOGICE3" => SiteScope::new("OLOGIC_Y", Axes::Y),
        "BUFHCE" => SiteScope::new("BUFHCE.BUFHCE_X", Axes::XY).rows(12),
        "BUFGCTRL" => SiteScope::new("BUFGCTRL.BUFGCTRL_X", Axes::XY).rows(16),
        _ => return None,
    })
}

/// The site type and feature of each bit that a route through a site needs. The
/// features match openXC7/nextpnr 3875a79.
pub(crate) fn route_through(
    site_type: &str,
    source: &str,
    destination: &str,
) -> Option<&'static [(&'static str, &'static str)]> {
    Some(match (site_type, source, destination) {
        ("OLOGICE3", "D1", "OQ") => &[
            ("OLOGICE3", "OMUX.D1"),
            ("OLOGICE3", "OQUSED"),
            ("OLOGICE3", "OSERDES.DATA_RATE_TQ.BUF"),
        ],
        ("OLOGICE3", "T1", "TQ") => &[("OLOGICE3", "ZINV_T1")],
        ("ILOGICE3", "D", "O") => &[("IDELAYE2", "IDELAY_TYPE_FIXED"), ("ILOGICE3", "ZINV_D")],
        ("BUFHCE", "I", "O") => &[("BUFHCE", "IN_USE"), ("BUFHCE", "ZINV_CE")],
        _ => return None,
    })
}
