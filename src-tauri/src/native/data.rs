use dia4_overlay_lib::{vision::NormRect, worker::AutoWorldMatch};
use serde::{Deserialize, Serialize};
use std::{fs, io};
use windows_sys::Win32::Graphics::GdiPlus::PointF;

#[derive(Clone, Copy, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn at(self, rect: NormRect) -> PointF {
        PointF {
            X: rect.x + self.x * rect.width,
            Y: rect.y + self.y * rect.height,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub id: String,
    pub name: String,
    pub aspect_ratio: f32,
    pub is_loop: bool,
    pub bounds_in_sanctuary: NormRect,
    pub waypoint_pos: Option<Point>,
    pub route_points: Vec<Point>,
    pub path_vertices: Vec<Point>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HellwormSite {
    #[serde(flatten)]
    pub point: Point,
    pub route_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Atlas {
    pub hellworm_sites: Vec<HellwormSite>,
    pub routes: Vec<Route>,
    pub sanctuary_aspect_ratio: f32,
}

impl Atlas {
    pub fn load() -> io::Result<Self> {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/sanctuaryHellworms.json.z"));
        Ok(serde_json::from_reader(flate2::read::ZlibDecoder::new(
            bytes.as_slice(),
        ))?)
    }
    pub fn index(&self, id: &str) -> Option<usize> {
        self.routes.iter().position(|r| r.id == id)
    }
    fn bounds(&self, id: &str) -> Option<NormRect> {
        if id == "sanctuary-overview" {
            Some(NormRect {
                x: 0.,
                y: 0.,
                width: 1.,
                height: 1.,
            })
        } else {
            self.index(id).map(|i| self.routes[i].bounds_in_sanctuary)
        }
    }
    pub fn frame(&self, m: &AutoWorldMatch, target: &str) -> Option<NormRect> {
        if target == m.route_id {
            return Some(m.rect);
        }
        let src = self.bounds(&m.route_id)?;
        let dest = self.bounds(target)?;
        let sx = m.rect.width / src.width;
        let sy = m.rect.height / src.height;
        Some(NormRect {
            x: m.rect.x + (dest.x - src.x) * sx,
            y: m.rect.y + (dest.y - src.y) * sy,
            width: dest.width * sx,
            height: dest.height * sy,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Options {
    pub sanctuary: bool,
    #[serde(default)]
    pub hide_extra: bool,
    #[serde(default)]
    pub compatibility: bool,
    #[serde(default)]
    pub hide_boss: bool,
    #[serde(default = "default_keys")]
    pub hotkeys: [u8; 2],
}

fn default_keys() -> [u8; 2] {
    super::hotkeys::DEFAULT
}
impl Options {
    pub fn load() -> Self {
        dia4_overlay_lib::data_dir()
            .and_then(|p| fs::read(p.join("display.json")).ok())
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .map(|mut o| {
                if !super::hotkeys::valid(o.hotkeys) {
                    o.hotkeys = default_keys();
                }
                o
            })
            .unwrap_or(Self {
                sanctuary: false,
                hide_extra: false,
                compatibility: false,
                hide_boss: false,
                hotkeys: default_keys(),
            })
    }
    pub fn save(&self) -> io::Result<()> {
        let dir = dia4_overlay_lib::data_dir().ok_or_else(|| io::Error::other("LOCALAPPDATA"))?;
        fs::create_dir_all(&dir)?;
        let temp = dir.join(format!("display-{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec(self)?)?;
        let dest = dir.join("display.json");
        // A scanner or a reader without FILE_SHARE_DELETE can hold the old
        // file briefly. Keep the previous complete settings until replacement.
        for attempt in 0..5 {
            match fs::rename(&temp, &dest) {
                Ok(()) => return Ok(()),
                Err(e) if attempt < 4 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Err(e) => {
                    let _ = fs::remove_file(&temp);
                    return Err(e);
                }
            }
        }
        unreachable!()
    }
}

pub use dia4_overlay_lib::automatch::preview;
