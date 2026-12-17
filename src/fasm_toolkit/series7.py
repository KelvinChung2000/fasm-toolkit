"""Site facts for 7-series devices that the Project X-Ray database leaves out.

The route-through features match openXC7/nextpnr 3875a79.
"""

from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class SiteScope:
    """The prefix of a site's features inside its tile."""

    template: str
    rows: int = 2

    def prefix(self, *, x: int, y: int) -> str:
        """Return the prefix for the site at ``x`` and ``y``."""
        return self.template.format(x=x % 2, y=y % self.rows)


@dataclass(frozen=True, slots=True)
class RouteThrough:
    """A route that enters a site at ``source`` and leaves it at ``destination``."""

    site_type: str
    source: str
    destination: str


CLOCK_TILES = ("CLK_", "HCLK_")
"""The prefixes of tile types with routing settings that are not PIPs."""

SITE_SCOPES = {
    "SLICEL": SiteScope("SLICEL_X{x}"),
    "SLICEM": SiteScope("SLICEM_X{x}"),
    "IOB33": SiteScope("IOB_Y{y}"),
    "IOB33M": SiteScope("IOB_Y{y}"),
    "IOB33S": SiteScope("IOB_Y{y}"),
    "IDELAYE2": SiteScope("IDELAY_Y{y}"),
    "ILOGICE3": SiteScope("ILOGIC_Y{y}"),
    "OLOGICE3": SiteScope("OLOGIC_Y{y}"),
    "BUFHCE": SiteScope("BUFHCE.BUFHCE_X{x}Y{y}", rows=12),
    "BUFGCTRL": SiteScope("BUFGCTRL.BUFGCTRL_X{x}Y{y}", rows=16),
}

ROUTE_THROUGHS: dict[RouteThrough, tuple[tuple[str, str], ...]] = {
    RouteThrough("OLOGICE3", source="D1", destination="OQ"): (
        ("OLOGICE3", "OMUX.D1"),
        ("OLOGICE3", "OQUSED"),
        ("OLOGICE3", "OSERDES.DATA_RATE_TQ.BUF"),
    ),
    RouteThrough("OLOGICE3", source="T1", destination="TQ"): (("OLOGICE3", "ZINV_T1"),),
    RouteThrough("ILOGICE3", source="D", destination="O"): (
        ("IDELAYE2", "IDELAY_TYPE_FIXED"),
        ("ILOGICE3", "ZINV_D"),
    ),
    RouteThrough("BUFHCE", source="I", destination="O"): (
        ("BUFHCE", "IN_USE"),
        ("BUFHCE", "ZINV_CE"),
    ),
}
"""The site type and feature of each bit that a route-through needs."""
