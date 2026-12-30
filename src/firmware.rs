//! Talks to Gigabyte's firmware through WMI. Only the names in `READS` and `WRITES` can ever be used.
use crate::{config::TABLE_POINTS, ec::{Ec, Table}, hw::Result, log, wishes::Wishes};
use std::{sync::Arc, time::Duration};
use windows::{
    Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
        Com::*,
        Memory::{CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE},
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::VARIANT,
        Wmi::*,
    },
    },
    core::{BSTR, HRESULT, HSTRING, IUnknown, PCWSTR, Param, w},
};

const READS: [&str; 14] = [
    "getCpuTemp", "getGpuTemp1", "getRpm1", "getRpm2", "GetCPUFanDuty", "GetGPUFanDuty", "GetAutoFanStatus", "GetFixedFanStatus", "GetStepFanStatus",
    "GetNvThermalTarget", "GetPEG2orSG2",
    "GetFanIndexValue", "GetChargePolicy", "GetChargeStop",
];
const WRITES: [&str; 12] = [
    "SetCurrentFanStep", "SetFixedFanSpeed", "SetGPUFanDuty", "SetNvThermalTarget", "SetTppStatus", "SetPEG2orSG2",
    "SetAutoFanStatus", "SetFixedFanStatus", "SetStepFanStatus", "SetFanIndexValue", "SetChargePolicy", "SetChargeStop",
];

const DENIED: HRESULT = HRESULT(0x8004_1003_u32 as i32);

fn explain(e: windows::core::Error) -> String {
    log::once(format!("firmware: {e:?}"));
    if e.code() == DENIED {
        "Windows refused access to the laptop's controls. Start Aileron as administrator.".into()
    } else {
        format!("The laptop didn't answer. {} ({:#010x})", e.message(), e.code().0)
    }
}

/// Lets a connection act with this program's rights. Every WMI object needs it.
/// The setting belongs to one interface pointer, so `proxy` must be passed on as it is: casting it first would set it on another.
pub fn trust<'a, P>(proxy: &'a P) -> windows::core::Result<()>
where
    &'a P: Param<IUnknown>,
{
    unsafe { CoSetProxyBlanket(proxy, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE) }
}

/// Opens Windows' hardware management. The calling thread must have COM started.
pub fn connect() -> windows::core::Result<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let none = BSTR::new();
        let services = locator.ConnectServer(&BSTR::from("root\\WMI"), &none, &none, &none, 0, &none, None)?;
        trust(&services)?;
        Ok(services)
    }
}

pub fn missing() -> windows::core::Error {
    windows::core::Error::from_hresult(HRESULT(WBEM_E_NOT_FOUND.0))
}

/// The first object of a class.
pub fn first(services: &IWbemServices, class: &str) -> windows::core::Result<IWbemClassObject> {
    unsafe {
        let list = services.CreateInstanceEnum(&BSTR::from(class), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        trust(&list)?;
        let (mut found, mut n) = ([None], 0);
        list.Next(5000, &mut found, &mut n).ok()?;
        found[0].take().ok_or_else(missing)
    }
}

pub fn field(object: &IWbemClassObject, name: PCWSTR) -> windows::core::Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { object.Get(name, 0, &mut v, None, None)? };
    Ok(v)
}

/// One WMI class whose methods can be called.
pub struct Methods {
    services: IWbemServices,
    path: BSTR,
    class: IWbemClassObject,
}

impl Methods {
    pub fn open(services: &IWbemServices, class: &str) -> windows::core::Result<Self> {
        let path = BSTR::try_from(&field(&first(services, class)?, w!("__PATH"))?)?;
        let mut form = None;
        unsafe { services.GetObject(&BSTR::from(class), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut form), None)? };
        Ok(Self { services: services.clone(), path, class: form.ok_or_else(missing)? })
    }

    pub fn call(&self, method: &str, inputs: &[(PCWSTR, i32)]) -> windows::core::Result<Option<IWbemClassObject>> {
        unsafe {
            let input = if inputs.is_empty() {
                None
            } else {
                let mut form = None;
                self.class.GetMethod(&HSTRING::from(method), 0, &mut form, std::ptr::null_mut())?;
                let input = form.ok_or_else(missing)?.SpawnInstance(0)?;
                for (name, v) in inputs {
                    // Some take a byte and some a 16-bit number, which WMI wants as a 32-bit one.
                    let mut kind = 0;
                    input.Get(*name, 0, &mut VARIANT::default(), Some(&mut kind), None)?;
                    let v = if kind == CIM_UINT8.0 { VARIANT::from(*v as u8) } else { VARIANT::from(*v) };
                    input.Put(*name, 0, &v, 0)?;
                }
                Some(input)
            };
            let mut out = None;
            self.services.ExecMethod(&self.path, &BSTR::from(method), WBEM_GENERIC_FLAG_TYPE(0), None, input.as_ref(), Some(&mut out), None)?;
            Ok(out)
        }
    }
}

/// The curve the controller holds, shared by the tray and the window. Empty after a restart, like the controller may be.
struct Held(Option<*mut [u8; HELD]>);
/// Whether it is filled, then the points.
const HELD: usize = 1 + 2 * TABLE_POINTS;

impl Held {
    fn open() -> Self {
        // Neither handle nor view is ever closed: Windows does that when the program ends.
        let go = || unsafe {
            let map = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, HELD as u32, w!("Local\\AileronCurve"))?;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, HELD).Value;
            if view.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(view) }
        };
        Self(go().inspect_err(|e: &windows::core::Error| log::write(format!("no shared curve: {e:?}"))).ok().map(|v| v.cast()))
    }
    fn get(&self) -> Option<Table> {
        let raw = unsafe { self.0?.read_volatile() };
        (raw[0] == 1).then(|| std::array::from_fn(|i| (raw[1 + 2 * i], raw[2 + 2 * i])))
    }
    fn set(&self, table: Option<Table>) {
        let Some(view) = self.0 else { return };
        let mut raw = [0; HELD];
        if let Some(t) = table {
            raw[0] = 1;
            raw[1..].copy_from_slice(&t.map(|p| [p.0, p.1]).concat());
        }
        unsafe { view.write_volatile(raw) };
    }
}

pub struct Firmware {
    read: Methods,
    write: Methods,
    held: Held,
    wishes: Arc<Wishes>,
}

impl Firmware {
    pub fn open(wishes: &Arc<Wishes>) -> Result<Self> {
        let go = || {
            let services = connect()?;
            Ok(Self { read: Methods::open(&services, "GB_WMIACPI_Get")?, write: Methods::open(&services, "GB_WMIACPI_Set")?, held: Held::open(), wishes: wishes.clone() })
        };
        go().map_err(explain)
    }

    fn data(&self, method: &str) -> windows::core::Result<u16> {
        u16::try_from(&field(&self.read.call(method, &[])?.ok_or_else(missing)?, w!("Data"))?)
    }
}

impl Ec for Firmware {
    fn get(&mut self, name: &str) -> Result<u16> {
        // The firmware spells some of its names with a small g.
        let method = READS.into_iter().find(|m| &m[3..] == name).ok_or_else(|| format!("{name} isn't a reading Aileron uses."))?;
        self.data(method).map_err(explain)
    }

    fn set(&mut self, name: &str, value: u8) -> Result<()> {
        let method = WRITES.into_iter().find(|m| &m[3..] == name).ok_or_else(|| format!("{name} isn't a setting Aileron changes."))?;
        log::write(format!("{method} {value}"));
        self.write.call(method, &[(w!("Data"), value.into())]).map(drop).map_err(|e| format!("{e:?}"))
    }

    fn point(&mut self, i: u8) -> Result<(u8, u8)> {
        let go = || {
            let out = self.read.call("GetFanIndexValue", &[(w!("Index"), i.into())])?.ok_or_else(missing)?;
            // Gigabyte's spelling.
            Ok((u16::try_from(&field(&out, w!("Temperture"))?)? as u8, u16::try_from(&field(&out, w!("Value"))?)? as u8))
        };
        go().map_err(explain)
    }

    fn set_point(&mut self, i: u8, (temp, speed): (u8, u8)) -> Result<()> {
        let inputs = [(w!("Index"), i.into()), (w!("Temperture"), temp.into()), (w!("Value"), speed.into())];
        self.write.call("SetFanIndexValue", &inputs).map(drop).map_err(|e| format!("{e:?}"))
    }

    fn known(&self) -> Option<Table> {
        self.held.get()
    }
    fn remember(&mut self, table: Option<Table>) {
        self.held.set(table);
    }
    fn wait(&mut self, time: Duration) {
        self.wishes.pause(time);
    }
    fn overtaken(&self) -> bool {
        self.wishes.overtaken()
    }

    fn note(&mut self, line: String) {
        log::write(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_and_the_window_share_the_curve() {
        let (a, b) = (Held::open(), Held::open());
        assert!(a.0.is_some() && a.0 != b.0);
        assert_eq!(b.get(), None);
        let t: Table = std::array::from_fn(|i| (i as u8 * 6, i as u8 * 16));
        a.set(Some(t));
        assert_eq!(b.get(), Some(t));
        b.set(None);
        assert_eq!(a.get(), None);
    }
}
