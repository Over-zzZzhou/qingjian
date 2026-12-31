// QJIC0001 | 10 active bits | 8 x 2256 premultiplied ARGB | 2 x 64² straight BGRA | editor JSON
use std::{time::SystemTime, io::Read, path::PathBuf};
const BRAND: usize = 10 + 8 * 2256 * 4;
const END: usize = BRAND + 32768;
fn path() -> Option<PathBuf> {
    Some(qingjian_platform::dirs::user_dir()?.join("indicator.qji"))
}
fn read() -> Option<Vec<u8>> {
    let mut buf = vec![0; END];
    std::fs::File::open(path()?).ok()?.read_exact(&mut buf).ok()?;
    (&buf[..8] == b"QJIC0001" && buf[9] <= 3).then_some(buf)
}
pub(super) fn poll(stamp: &mut Option<SystemTime>, icons: &mut (u32, Vec<u32>)) {
    let now = path().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
    if now == *stamp { return; }
    *stamp = now;
    *icons = read().filter(|b| b[8] != 0).map(|b| {
        let mut pixels = vec![u32::from(b[8])];
        pixels.extend(b[10..BRAND].chunks_exact(4).map(|p| u32::from_le_bytes([p[0],p[1],p[2],p[3]])));
        let id = pixels.iter().fold(2166136261u32, |h,p| (h ^ *p).wrapping_mul(16777619));
        (id.max(1), pixels)
    }).unwrap_or_default();
    #[cfg(windows)]
    crate::ui::taskbar_icon::sync();
}
#[cfg(windows)]
pub(crate) fn brand(light: bool) -> Option<Vec<u8>> {
    let b = read()?;
    if b[9] & (1 << usize::from(light)) == 0 { return None; }
    let pos = BRAND + usize::from(light)*16384;
    let mut ico = vec![0,0,1,0,1,0,64,64,0,0,1,0,32,0];
    for x in [16936u32,22,40,64,128,0x00200001,0,16384,0,0,0,0] {
        ico.extend_from_slice(&x.to_le_bytes());
    }
    for row in b[pos..pos+16384].chunks_exact(256).rev() { ico.extend_from_slice(row); }
    ico.resize(62+16384+512,0);
    Some(ico)
}
