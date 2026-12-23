use crate::device::PinId;
use crate::{Device, Fault, Lut, LutOutput, PipId, SiteId, Through};
use fasm::SettingValue;

pub(crate) fn unknown_option(
    device: &Device,
    site: SiteId,
    setting: &str,
    options: &[(String, Vec<u32>)],
    option: SettingValue,
) -> Fault {
    let known = options.iter().map(|(name, _)| name.clone());
    Fault::UnknownOption {
        site: device.site_name(site).to_owned(),
        setting: setting.to_owned(),
        option,
        known: known.map(SettingValue::Option).collect(),
    }
}

pub(crate) fn unknown_lut_output(device: &Device, site: SiteId, lut: &Lut, output: &str) -> Fault {
    let known = lut.outputs.iter().map(|output| output.name.clone());
    Fault::UnknownLutOutput {
        site: device.site_name(site).to_owned(),
        lut: lut.name.clone(),
        output: output.to_owned(),
        known: known.collect(),
    }
}

pub(crate) fn unknown_lut_input(
    device: &Device,
    site: SiteId,
    lut: &Lut,
    output: &LutOutput,
    input: &str,
) -> Fault {
    Fault::UnknownLutInput {
        site: device.site_name(site).to_owned(),
        lut: lut.name.clone(),
        output: output.name.clone(),
        input: input.to_owned(),
        known: output.inputs.clone(),
    }
}

/// The PIP from `entry` through its Bel to `exit`.
pub(crate) fn pip_through(device: &Device, entry: PinId, exit: PinId) -> Result<PipId, Box<Fault>> {
    let [from, to] = [entry, exit].map(|pin| device.pin_wire(pin));
    let pip = device.pip(from, to).ok();
    let pip = pip.filter(|&pip| device.site_through(pip) == Some(entry.site));
    pip.ok_or_else(|| {
        let fault = Fault::NoPathThrough {
            through: Through {
                site: device.site_name(entry.site).to_owned(),
                entry: device.pin_name(entry).to_owned(),
                exit: device.pin_name(exit).to_owned(),
            },
            known: device.paths_through(entry.site),
        };
        fault.into()
    })
}
