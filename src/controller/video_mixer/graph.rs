use crate::video_media::{self, Media};
use std::{process::Command, sync::Arc, time::Instant};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Effect {
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub hue: i32,
    pub blur: i32,
    pub sepia: i32,
    pub gray: i32,
    pub invert: i32,
}
impl Default for Effect {
    fn default() -> Self {
        Self {
            brightness: 100,
            contrast: 100,
            saturation: 100,
            hue: 0,
            blur: 0,
            sepia: 0,
            gray: 0,
            invert: 0,
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    pub on: bool,
    pub rgb: [u8; 3],
    pub tolerance: i32,
    pub smooth: i32,
}
impl Default for Key {
    fn default() -> Self {
        Self {
            on: false,
            rgb: [0, 255, 0],
            tolerance: 20,
            smooth: 10,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Transition {
    pub at: Instant,
    pub from: f64,
    pub to: f64,
    pub duration: f64,
    pub style: i32,
    pub easing: i32,
}
impl Transition {
    pub fn value(self, now: Instant) -> f64 {
        let t =
            (now.saturating_duration_since(self.at).as_secs_f64() / self.duration).clamp(0., 1.);
        let v = match self.easing {
            1 => t * t,
            2 => 1. - (1. - t).powi(2),
            3 => t * t * (3. - 2. * t),
            _ => t,
        };
        self.from + (self.to - self.from) * v
    }
}
#[derive(Clone)]
pub(super) struct Source {
    pub media: Option<Arc<Media>>,
    pub position: f64,
    pub rate: f64,
}
#[derive(Clone)]
pub(super) struct Plan {
    pub clock: Instant,
    pub sources: [Source; 2],
    pub fx: [Effect; 3],
    pub key: [Key; 2],
    pub layout: i32,
    pub ratio: i32,
    pub cross: f64,
    pub transition: Option<Transition>,
}
impl Plan {
    pub fn moving(&self) -> bool {
        self.sources
            .iter()
            .any(|d| d.media.is_some() && d.rate > 0.)
    }

    pub fn size(&self) -> (u32, u32) {
        let aspect = match self.ratio {
            1 => 16. / 9.,
            2 => 4. / 3.,
            3 => 1.,
            _ => self
                .sources
                .iter()
                .find_map(|s| {
                    s.media
                        .as_ref()
                        .map(|m| f64::from(m.width) / f64::from(m.height))
                })
                .unwrap_or(16. / 9.),
        };
        let even = |v: f64| ((v / 2.).round() as u32 * 2).max(2);
        if aspect >= 16. / 9. {
            (1920, even(1920. / aspect).min(1080))
        } else {
            (even(1080. * aspect).min(1920), 1080)
        }
    }
    pub fn command(&self) -> Result<Command, String> {
        let mut cmd = video_media::tool("ffmpeg")?;
        cmd.args(["-nostdin", "-filter_complex_threads", "2"]);
        let (w, h) = self.size();
        let mut graph = Vec::new();
        for (i, s) in self.sources.iter().enumerate() {
            let timing = if let Some(media) = &s.media {
                let last = (media.duration - 1. / media.fps.max(1.)).max(0.);
                cmd.args([
                    "-threads",
                    "2",
                    "-ss",
                    &format!("{:.6}", s.position.clamp(0., last)),
                ]);
                video_media::local_input(&mut cmd, &media.path)?;
                if s.rate <= 0. {
                    "trim=end_frame=1,loop=loop=-1:size=1:start=0,settb=AVTB,setpts=N/(30*TB)"
                        .into()
                } else {
                    format!(
                        "settb=AVTB,setpts=(PTS-STARTPTS)/{:.8},fps=30,tpad=stop_mode=clone:stop=-1",
                        s.rate
                    )
                }
            } else {
                cmd.args(["-f", "lavfi", "-i", "color=c=black:s=16x16:r=30"]);
                "null".into()
            };
            graph.push(format!(
                "[{i}:v:0]{timing},fps=30,scale={w}:{h}:force_original_aspect_ratio=decrease:\
                 force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=rgb24[d{i}]"
            ));
        }
        // One timestamped pair per read. Keep effects and mixing downstream so
        // changes to the controls never reset the two decoder clocks.
        graph.push("[d0][d1]vstack=inputs=2,format=rgb24[out]".into());
        if !self.moving() {
            cmd.args(["-frames:v", "1"]);
        }
        cmd.args([
            "-filter_complex",
            &graph.join(";"),
            "-map",
            "[out]",
            "-an",
            "-sn",
            "-dn",
            "-threads",
            "1",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        Ok(cmd)
    }
}
