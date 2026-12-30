//! Turns the raw answers drives give into something to show. No system calls here, so it can be tested anywhere.
use crate::hw::Drive;

/// Size of the NVMe health page.
pub const HEALTH_LEN: usize = 512;

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
/// NVMe counters are 128 bits wide; real drives never reach the upper half.
fn count(b: &[u8], i: usize) -> u64 {
    u64::from(u32_at(b, i)) | u64::from(u32_at(b, i + 4)) << 32
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Sizes the way drive makers count them: 1 TB is 1000 GB.
pub fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1e4 { format!("{:.1} TB", gb / 1e3) } else if gb >= 995.0 { format!("{:.2} TB", gb / 1e3).replace(".00", "") } else { format!("{gb:.0} GB") }
}

/// Model and firmware from Windows' storage device descriptor.
pub fn descriptor(b: &[u8]) -> Option<(String, String, u32)> {
    if b.len() < 32 {
        return None;
    }
    let text = |field: usize| {
        let at = u32_at(b, field) as usize;
        let s = if at == 0 { &[][..] } else { b.get(at..).unwrap_or_default() };
        String::from_utf8_lossy(s.split(|&c| c == 0).next().unwrap_or_default()).trim().to_string()
    };
    // Vendor id is empty on NVMe drives. The serial number at 24 is deliberately not read.
    let name = format!("{} {}", text(12), text(16)).trim().to_string();
    Some((name, text(20), u32_at(b, 28)))
}

/// Fills in health from an NVMe health page.
pub fn health(drive: &mut Drive, p: &[u8; HEALTH_LEN]) {
    let warning = p[0];
    let kelvin = u16_at(p, 1);
    let data = |i| size(count(p, i).saturating_mul(512_000));
    drive.healthy = warning == 0 && p[3] >= p[4];
    drive.life_left = Some(100u8.saturating_sub(p[5]));
    drive.temp = (kelvin > 0).then_some(kelvin as f32 - 273.15);
    drive.smart = vec![
        ("Critical warning", if warning == 0 { "None".into() } else { format!("Code {warning:#04x}") }),
        ("Available spare", format!("{}%", p[3])),
        ("Spare threshold", format!("{}%", p[4])),
        ("Percentage used", format!("{}%", p[5])),
        ("Data read", data(32)),
        ("Data written", data(48)),
        ("Power-on time", format!("{} hours", thousands(count(p, 128)))),
        ("Unsafe shutdowns", thousands(count(p, 144))),
        ("Media errors", thousands(count(p, 160))),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_health_page() {
        let mut p = [0u8; HEALTH_LEN];
        p[1..3].copy_from_slice(&311u16.to_le_bytes());
        (p[3], p[4], p[5]) = (100, 5, 6);
        p[48..56].copy_from_slice(&25_000_000u64.to_le_bytes());
        p[128..136].copy_from_slice(&3_210u64.to_le_bytes());
        let mut d = Drive::default();
        health(&mut d, &p);
        assert!(d.healthy);
        assert_eq!((d.life_left, d.temp.unwrap().round()), (Some(94), 38.0));
        assert_eq!(d.smart[5].1, "12.8 TB");
        assert_eq!(d.smart[6].1, "3,210 hours");
        p[0] = 4;
        p[5] = 140;
        health(&mut d, &p);
        assert!(!d.healthy && d.life_left == Some(0));
    }

    #[test]
    fn reads_a_descriptor_and_survives_a_bad_one() {
        let mut b = vec![0u8; 80];
        b[16] = 40;
        b[20] = 60;
        b[28] = 17;
        b[40..49].copy_from_slice(b"SAMPLE1TB");
        b[60..68].copy_from_slice(b"FW-1.0.0");
        assert_eq!(descriptor(&b), Some(("SAMPLE1TB".into(), "FW-1.0.0".into(), 17)));
        b[16] = 250;
        assert_eq!(descriptor(&b).unwrap().0, "");
        assert_eq!(descriptor(&b[..8]), None);
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!((size(1_000_204_886_016), size(512_110_190_592)), ("1 TB".into(), "512 GB".into()));
    }
}
