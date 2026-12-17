use fasm_device::{Constant, DeviceError, PipKind, Routing, SetFeature, Sites, Target};
use fasm_prjxray::{LoadError, PipId, PrjxrayDevice};
use rstest::{fixture, rstest};
use std::path::{Path, PathBuf};

fn database() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/two-tile")
}

#[fixture]
fn device() -> PrjxrayDevice {
    PrjxrayDevice::load(&database(), "part-1").unwrap()
}

fn pip(device: &PrjxrayDevice, (tile, source): (&str, &str), destination: &str) -> PipId {
    let tile = device.tile(tile).unwrap();
    let wire = |name| device.wire(tile, name).unwrap();
    device.pip(wire(source), wire(destination)).unwrap()
}

fn feature(text: &str) -> SetFeature {
    fasm::parse(text).unwrap().remove(0).set_feature.unwrap()
}

#[rstest]
#[case("A", "B", PipKind::Programmable)]
#[case("LONG0", "LONG1", PipKind::Programmable)]
#[case("LONG1", "LONG0", PipKind::Programmable)]
#[case("B", "C", PipKind::Always)]
#[case("VCC", "B", PipKind::Default)]
#[case("A", "C", PipKind::Hint)]
fn pip_feature_resolves_to_the_same_pip(
    device: PrjxrayDevice,
    #[case] source: &str,
    #[case] destination: &str,
    #[case] kind: PipKind,
) {
    let pip = pip(&device, ("INT_X0Y0", source), destination);
    assert_eq!(device.kind(pip), kind);
    let feature = device.feature(pip).unwrap();
    assert_eq!(device.resolve(&feature).unwrap(), Target::Pip(pip));
}

#[rstest]
fn undocumented_pip_has_no_feature(device: PrjxrayDevice) {
    let pip = pip(&device, ("INT_X0Y0", "VCC"), "C");
    assert_eq!(
        device.feature(pip).unwrap_err().to_string(),
        "the database has no feature for PIP INT_X0Y0.C.VCC"
    );
}

#[rstest]
#[case::tile("INT_X9Y9.FF.ZINI", "the device has no tile 'INT_X9Y9'")]
#[case::name(
    "INT_X0Y0.FF.TYPO",
    "tile type INT has no feature 'FF.TYPO' (from INT_X0Y0.FF.TYPO)"
)]
#[case::undocumented_pip(
    "INT_X0Y0.C.VCC",
    "tile type INT has no feature 'C.VCC' (from INT_X0Y0.C.VCC)"
)]
#[case::bit(
    "INT_X0Y0.LUT.INIT[2:0] = 3'b1",
    "feature INT_X0Y0.LUT.INIT has no bit 2"
)]
#[case::outside_the_alias(
    "HALF_X0Y1.LUT.INIT[0]",
    "tile type HALF has no feature 'LUT.INIT' (from HALF_X0Y1.LUT.INIT)"
)]
fn unknown_feature_is_rejected(device: PrjxrayDevice, #[case] text: &str, #[case] message: &str) {
    assert_eq!(
        device.resolve(&feature(text)).unwrap_err().to_string(),
        message
    );
}

#[rstest]
#[case::pseudo_pip_tag(
    "ppips_int.db",
    "INT.C.B sometimes\n",
    "unknown pseudo PIP tag 'sometimes'"
)]
#[case::foreign_feature(
    "segbits_int.db",
    "OTHER.B.A 00_01\n",
    "'OTHER.B.A' is not a INT feature"
)]
#[case::part(
    "mapping/parts.yaml",
    "other:\n  device: chip\n",
    "has no part 'part-1'"
)]
fn malformed_database_is_rejected(#[case] file: &str, #[case] text: &str, #[case] message: &str) {
    let copy = tempfile::tempdir().unwrap();
    for entry in walkdir(&database()) {
        let target = copy.path().join(entry.strip_prefix(database()).unwrap());
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(&entry, target).unwrap();
    }
    std::fs::write(copy.path().join(file), text).unwrap();
    let Err(error) = PrjxrayDevice::load(copy.path(), "part-1") else {
        panic!("the database loaded");
    };
    assert!(error.to_string().ends_with(message), "{error}");
}

fn walkdir(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walkdir(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

#[rstest]
#[case(("INT_X0Y0", "LONG1"), ("HALF_X0Y1", "LONG0"), true)]
#[case(("INT_X0Y0", "LONG0"), ("HALF_X0Y1", "LONG0"), false)]
#[case(("INT_X0Y0", "A"), ("INT_X0Y0", "B"), false)]
fn wires_joined_across_tiles_share_a_node(
    device: PrjxrayDevice,
    #[case] first: (&str, &str),
    #[case] second: (&str, &str),
    #[case] shared: bool,
) {
    let node = |(tile, wire)| device.node(device.wire(device.tile(tile).unwrap(), wire).unwrap());
    assert_eq!(node(first) == node(second), shared);
}

#[rstest]
#[case("GND", Some(Constant::Gnd))]
#[case("VCC", Some(Constant::Vcc))]
#[case("A", None)]
fn tie_off(device: PrjxrayDevice, #[case] wire: &str, #[case] constant: Option<Constant>) {
    let tile = device.tile("INT_X0Y0").unwrap();
    assert_eq!(device.tie_off(device.wire(tile, wire).unwrap()), constant);
}

#[rstest]
#[case::plain(("A", "B"), Ok(vec!["INT_X0Y0.B.A"]))]
#[case::route_through(
    ("CLK_IN", "CLK_OUT"),
    Ok(vec!["INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE", "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE"])
)]
#[case::unknown_route_through(
    ("LUT_IN", "LUT_OUT"),
    Err("no configuration is known for a route through SLICEL SLICE_X3Y0 from A1 to A")
)]
fn pip_configuration(
    device: PrjxrayDevice,
    #[case] (source, destination): (&str, &str),
    #[case] expected: Result<Vec<&str>, &str>,
) {
    let pip = pip(&device, ("INT_X0Y0", source), destination);
    let configuration = device.configuration(pip).map_err(|error| error.to_string());
    let names = configuration.map(|features| {
        features
            .iter()
            .map(|feature| feature.feature().to_owned())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        names,
        expected
            .map(|names| names.into_iter().map(str::to_owned).collect())
            .map_err(str::to_owned)
    );
}

#[rstest]
#[case("INT_X0Y0.SLICEL_X1.ALUT.INIT", Some(("SLICE_X3Y0", "ALUT.INIT")))]
#[case("INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE", Some(("BUFHCE_X1Y13", "IN_USE")))]
#[case("INT_X0Y0.LUT.INIT", None)]
fn site_feature_is_found_by_its_full_name(
    device: PrjxrayDevice,
    #[case] name: &str,
    #[case] expected: Option<(&str, &str)>,
) {
    let found = device.find_site_feature(name);
    let found = found
        .as_ref()
        .map(|found| (device.site_name(found.site), found.name.as_str()));
    assert_eq!(found, expected);
    if let Some((site, short)) = expected {
        let site = device.site(site).unwrap();
        assert_eq!(device.site_feature(site, short).unwrap(), name);
    }
}

#[rstest]
fn unknown_site_names_are_rejected(device: PrjxrayDevice) {
    assert!(matches!(
        device.site("SLICE_X9Y9"),
        Err(DeviceError::UnknownSite { .. })
    ));
    let site = device.site("SLICE_X2Y0").unwrap();
    assert_eq!(
        device.pin(site, "NC").unwrap_err().to_string(),
        "site SLICE_X2Y0 has no routable pin 'NC'"
    );
    let tie_off = device.site("TIEOFF_X0Y0").unwrap();
    assert_eq!(
        device.site_feature(tie_off, "X").unwrap_err().to_string(),
        "the feature prefix of TIEOFF sites such as TIEOFF_X0Y0 is not known. Write the \
         features with their full names outside the instance"
    );
}

#[test]
fn missing_database_is_an_io_error() {
    let loaded = PrjxrayDevice::load(Path::new("/nonexistent"), "part-1");
    assert!(matches!(loaded, Err(LoadError::Io { .. })));
}
