//! H.264 with whatever encoder this ffmpeg has.
//!
//! A computer's ffmpeg has x264. The phone apps' one can't (x264 is GPL), so there the phone's
//! own encoder makes the video, through MediaCodec on Android and VideoToolbox on iOS. Those
//! have no quality setting, only a bitrate, which is worked out here from the picture. They can
//! also refuse a picture size or a setting, or be taken by another app, so a run on a phone has
//! more than one way to go ([`H264::ways`]).

use std::path::Path;

use super::probe::picture_length;
use super::{MediaInfo, MediaProblem, has_encoder, s};
use crate::error::VideoError;
use crate::tools::Tool;

/// The encoder that writes H.264.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum H264 {
    #[default]
    X264,
    MediaCodec,
    VideoToolbox,
}

/// The names in `ffmpeg -encoders`, the best one first.
const NAMES: [(&str, H264); 3] = [
    ("libx264", H264::X264),
    ("h264_mediacodec", H264::MediaCodec),
    ("h264_videotoolbox", H264::VideoToolbox),
];

/// Android's own encoder that runs on the processor: slow, but on every phone, and it takes
/// small and odd pictures that the chip refuses. Android 10 may have it only under the old name.
const ANDROID_SOFTWARE: [&str; 2] = ["c2.android.avc.encoder", "OMX.google.h264.encoder"];
/// The most it takes, in kbps.
const SOFTWARE_MAX_KBPS: u32 = 12_000;

/// The longest side a phone's encoder is asked for (4K), and the one that all of them take.
const LONGEST: u32 = 3840;
const SAFE_LONGEST: u32 = 1920;

/// Encoders on phones aren't asked for more frames a second than this.
pub const MAX_FPS: f64 = 60.0;

/// One way to encode H.264.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Way {
    pub encoder: H264,
    /// Android: the encoder on the processor instead of the chip's.
    pub software: Option<&'static str>,
    /// Ask for the High profile (better picture for the same size).
    pub high_profile: bool,
    /// The picture's longer side at most. `None`: any (x264).
    pub longest: Option<u32>,
    /// Android: keep to the bitrate, however the picture looks. Since Android 12 an encoder
    /// otherwise makes more of a video than it was asked for when that would look bad.
    pub steady: bool,
}

impl H264 {
    /// The encoder of an ffmpeg with these encoders (`ffmpeg -encoders`). x264 also when the
    /// list couldn't be read or has none of them: ffmpeg then says so itself.
    pub fn of(encoders: Option<&str>) -> H264 {
        Self::find(encoders.unwrap_or_default()).unwrap_or_default()
    }

    /// The encoder in the list, if there is one.
    pub fn find(encoders: &str) -> Option<H264> {
        NAMES
            .iter()
            .find(|(name, _)| has_encoder(encoders, name))
            .map(|(_, e)| *e)
    }

    /// What to try, in this order. x264 takes everything.
    pub fn ways(self) -> Vec<Way> {
        let best = Way {
            encoder: self,
            software: None,
            high_profile: true,
            longest: Some(LONGEST),
            steady: false,
        };
        // As little asked for as possible: an older chip, or one without the High profile.
        let plain = Way {
            high_profile: false,
            longest: Some(SAFE_LONGEST),
            ..best
        };
        match self {
            H264::X264 => vec![Way::default()],
            H264::VideoToolbox => vec![best, plain],
            H264::MediaCodec => {
                let software = ANDROID_SOFTWARE.map(|name| Way {
                    software: Some(name),
                    ..plain
                });
                [vec![best, plain], software.to_vec()].concat()
            }
        }
    }

    /// What to try when the result has to be a certain size.
    pub fn ways_to_a_size(self) -> Vec<Way> {
        let mut ways = self.ways();
        if self == H264::MediaCodec {
            for w in &mut ways {
                w.steady = true;
            }
            // Not every encoder can.
            let any = Way {
                steady: false,
                ..ways[1]
            };
            ways.insert(2, any);
        }
        ways
    }
}

impl Way {
    pub fn is_x264(&self) -> bool {
        self.encoder == H264::X264
    }

    /// ffmpeg's arguments for about `kbps`. `v` is the stream they are for (`v`, `v:0`).
    /// Not for x264, whose settings are with what uses it.
    pub fn args(&self, v: &str, kbps: u32, fps: Option<f64>) -> Vec<String> {
        let mut a = Vec::new();
        let mut set = |name: &str, value: &str| a.extend([format!("-{name}:{v}"), s(value)]);
        match self.encoder {
            H264::X264 => set("c", "libx264"),
            H264::MediaCodec => {
                set("c", "h264_mediacodec");
                if let Some(name) = self.software {
                    set("codec_name", name);
                }
                if self.steady {
                    set("bitrate_mode", "cbr");
                }
            }
            H264::VideoToolbox => {
                set("c", "h264_videotoolbox");
                // An encoder on the processor is better than none.
                set("allow_sw", "1");
            }
        }
        if self.high_profile {
            set("profile", "high");
        }
        let kbps = if self.software.is_some() {
            kbps.min(SOFTWARE_MAX_KBPS)
        } else {
            kbps
        };
        set("b", &format!("{kbps}k"));
        // A keyframe every four seconds. MediaCodec counts in whole seconds and would put one
        // in every second from ffmpeg's own default.
        set("g", &format!("{}", (rate(fps) * 4.0).round() as u32));
        // Slow motion, and files that claim hundreds of frames a second.
        set("fpsmax", &format!("{MAX_FPS}"));
        // The layout every chip takes (many refuse yuv420p).
        set("pix_fmt", "nv12");
        a
    }

    /// Whether a picture this big has to be made smaller first.
    pub fn too_big(&self, size: Option<(u32, u32)>) -> bool {
        match (self.longest, size) {
            (Some(max), Some((w, h))) => w.max(h) > max,
            // Unknown: the filter only ever makes it smaller.
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// The size it comes out in, for a picture of this size.
    pub fn fitted(&self, size: Option<(u32, u32)>) -> Option<(u32, u32)> {
        let (w, h) = size?;
        match self.longest {
            Some(max) if self.too_big(size) => {
                let part = max as f64 / w.max(h) as f64;
                let scaled = |x: u32| (x as f64 * part).round() as u32;
                Some((scaled(w), scaled(h)))
            }
            _ => size,
        }
    }

    /// The error means that the encoder didn't want to, and another way may work: not a full
    /// disk, a file that can't be read, or the user's stop.
    pub fn refused(&self, e: &VideoError) -> bool {
        !self.is_x264()
            && matches!(
                e,
                VideoError::ToolFailed {
                    tool: Tool::Ffmpeg,
                    ..
                }
            )
            && matches!(
                MediaProblem::of(e, ""),
                MediaProblem::Failed | MediaProblem::Encoder
            )
    }
}

/// Sees that a phone's encoder went on to the end of the video. Some stop early and don't say so,
/// and the rest of the video would be lost without a word.
pub(crate) struct ToTheEnd<'a> {
    /// `None`: nothing is checked.
    ffprobe: Option<&'a Path>,
    /// How long the picture should last.
    length: Option<f64>,
    /// Encoders that ended early, and where.
    short: Vec<(Way, f64)>,
}

impl<'a> ToTheEnd<'a> {
    /// For a video made of all of `source`, or of `part` (its start and length) of it.
    pub async fn new(
        ffprobe: Option<&'a Path>,
        source: &Path,
        part: Option<(f64, f64)>,
    ) -> ToTheEnd<'a> {
        let all = match ffprobe {
            Some(p) => picture_length(p, source).await,
            None => None,
        };
        ToTheEnd {
            ffprobe,
            length: match part {
                Some((start, length)) => all.map(|all| (all - start).min(length)),
                None => all,
            },
            short: Vec::new(),
        }
    }

    /// Whether `made`, made this `way`, is the whole video.
    pub async fn reached(&mut self, way: Way, made: &Path) -> bool {
        let (Some(ffprobe), Some(length)) = (self.ffprobe.filter(|_| !way.is_x264()), self.length)
        else {
            return true;
        };
        match picture_length(ffprobe, made).await {
            Some(got) => self.is_whole(way, got, length),
            // Not one picture in it.
            None => false,
        }
    }

    fn is_whole(&mut self, way: Way, got: f64, length: f64) -> bool {
        // The last picture may be on for a while, and its time is easily lost.
        if got >= length - (length / 10.0).clamp(0.3, 3.0) {
            return true;
        }
        // Another encoder stopped there too: that's all there is in a damaged file.
        let agreed = self.short.iter().any(|(w, at)| {
            let other = w.software != way.software || got > length / 2.0;
            other && (at - got).abs() < 0.2 + got * 0.02
        });
        self.short.push((way, got));
        if !agreed {
            tracing::warn!("{way:?} ended after {got} s of {length}");
        }
        agreed
    }
}

/// Frames a second as an encoder sees them.
fn rate(fps: Option<f64>) -> f64 {
    fps.filter(|f| *f >= 1.0).unwrap_or(30.0).min(MAX_FPS)
}

/// How good the picture should look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Like x264's `-preset fast -crf 23`.
    Standard,
    /// Like x264's `-preset medium -crf 20`.
    High,
}

/// The bitrate (kbps) at which a phone's encoder looks about like x264 at this quality: from
/// the size and the frame rate, but not much more than the source has.
pub fn kbps_for(look: Look, size: Option<(u32, u32)>, fps: Option<f64>, info: &MediaInfo) -> u32 {
    // Full HD at 30 frames a second. Bigger pictures and more frames need less than their
    // share more: neighbouring pixels and frames look alike.
    let base = match look {
        Look::Standard => 6_500.0,
        Look::High => 10_500.0,
    };
    let (w, h) = size.unwrap_or((1920, 1080));
    let pixels = w as f64 * h as f64 / (1920.0 * 1080.0);
    let want = base * pixels.powf(0.8) * (rate(fps) / 30.0).powf(0.6);
    // What H.264 needs to keep all that the source has.
    let source = info.video_kbps.filter(|k| *k > 0).map(|k| {
        let times = match info.video_codec.as_deref() {
            Some("av1") => 2.2,
            Some("hevc" | "vp9") => 1.8,
            _ => 1.3,
        };
        k as f64
            * if look == Look::High {
                times * 1.25
            } else {
                times
            }
    });
    want.min(source.unwrap_or(f64::MAX)).max(200.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANDROID: &str = " V....D h264_mediacodec      Android MediaCodec H.264 encoder (codec h264)\n A....D aac                  AAC (Advanced Audio Coding)\n";
    const IOS: &str = " V....D h264_videotoolbox    VideoToolbox H.264 Encoder (codec h264)\n";
    const PC: &str = " V....D libx264              libx264 H.264\n V....D h264_videotoolbox    VideoToolbox H.264 Encoder (codec h264)\n V....D h264_nvenc           NVIDIA NVENC H.264 encoder (codec h264)\n";

    #[test]
    fn x264_wherever_there_is_one() {
        assert_eq!(H264::of(Some(PC)), H264::X264);
        assert_eq!(H264::of(Some(ANDROID)), H264::MediaCodec);
        assert_eq!(H264::of(Some(IOS)), H264::VideoToolbox);
        // No list, or nothing Prism knows in it: ffmpeg is asked for x264, as before.
        assert_eq!(H264::of(None), H264::X264);
        assert_eq!(H264::of(Some(" V....D h264_nvenc  x\n")), H264::X264);
        assert_eq!(H264::find(" V....D h264_nvenc  x\n"), None);
    }

    #[test]
    fn each_encoder_gets_its_own_settings() {
        let join = |w: Way, v: &str| w.args(v, 6500, Some(29.97)).join(" ");
        let ways = H264::MediaCodec.ways();
        assert_eq!(ways.len(), 4);
        assert_eq!(
            join(ways[0], "v"),
            "-c:v h264_mediacodec -profile:v high -b:v 6500k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12"
        );
        assert_eq!(
            join(ways[1], "v:0"),
            "-c:v:0 h264_mediacodec -b:v:0 6500k -g:v:0 120 -fpsmax:v:0 60 -pix_fmt:v:0 nv12"
        );
        assert_eq!(
            join(ways[2], "v"),
            "-c:v h264_mediacodec -codec_name:v c2.android.avc.encoder -b:v 6500k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12"
        );
        assert!(join(ways[3], "v").contains("-codec_name:v OMX.google.h264.encoder -b:v 6500k"));
        // The processor's encoder has a limit of its own.
        let a = ways[2].args("v", 25_000, None);
        assert!(a.contains(&s("12000k")), "{a:?}");
        let ways = H264::VideoToolbox.ways();
        assert_eq!(ways.len(), 2);
        assert_eq!(
            join(ways[0], "v"),
            "-c:v h264_videotoolbox -allow_sw:v 1 -profile:v high -b:v 6500k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12"
        );
        assert_eq!(H264::X264.ways(), [Way::default()]);
    }

    #[test]
    fn a_size_needs_a_steady_bitrate() {
        let ways = H264::MediaCodec.ways_to_a_size();
        let all: Vec<String> = ways
            .iter()
            .map(|w| w.args("v", 900, None).join(" "))
            .collect();
        assert_eq!(
            all[0],
            "-c:v h264_mediacodec -bitrate_mode:v cbr -profile:v high -b:v 900k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12"
        );
        let steady: Vec<bool> = all.iter().map(|a| a.contains("cbr")).collect();
        assert_eq!(steady, [true, true, false, true, true]);
        assert!(!all[2].contains("codec_name") && all[3].contains("codec_name"));
        // The others follow the bitrate by themselves.
        for e in [H264::VideoToolbox, H264::X264] {
            assert_eq!(e.ways_to_a_size(), e.ways());
        }
    }

    #[test]
    fn an_encoder_that_stops_early_is_noticed() {
        let ways = H264::MediaCodec.ways();
        let new = || ToTheEnd {
            ffprobe: None,
            length: None,
            short: Vec::new(),
        };
        // A frame or two less is no loss.
        assert!(new().is_whole(ways[0], 59.5, 60.0) && new().is_whole(ways[0], 2.9, 3.0));
        assert!(!new().is_whole(ways[0], 3500.0, 3600.0) && !new().is_whole(ways[0], 2.0, 3.0));
        // The same chip stops at its first pictures again; the other encoder doesn't.
        let mut end = new();
        assert!(!end.is_whole(ways[0], 0.2, 60.0));
        assert!(!end.is_whole(ways[1], 0.2, 60.0));
        assert!(end.is_whole(ways[2], 60.0, 60.0));
        // The file itself ends early (damaged): both agree.
        let mut end = new();
        assert!(!end.is_whole(ways[0], 41.0, 60.0));
        assert!(end.is_whole(ways[1], 41.1, 60.0));
        let mut end = new();
        assert!(!end.is_whole(ways[0], 5.0, 60.0));
        assert!(!end.is_whole(ways[1], 5.0, 60.0));
        assert!(end.is_whole(ways[2], 5.0, 60.0));
    }

    #[test]
    fn pictures_the_encoder_cant_take_are_made_smaller() {
        let ways = H264::MediaCodec.ways();
        assert!(!ways[0].too_big(Some((3840, 2160))));
        assert!(!ways[0].too_big(Some((2160, 3840))));
        assert!(ways[0].too_big(Some((7680, 4320))));
        assert!(ways[1].too_big(Some((3840, 2160))));
        assert!(!ways[2].too_big(Some((1080, 1920))));
        assert!(ways[2].too_big(Some((1080, 2400))));
        assert!(!Way::default().too_big(Some((7680, 4320))));
        assert_eq!(ways[1].fitted(Some((2160, 3840))), Some((1080, 1920)));
        assert_eq!(ways[1].fitted(Some((640, 361))), Some((640, 361)));
        assert_eq!(ways[1].fitted(None), None);
    }

    fn source(codec: &str, kbps: u32) -> MediaInfo {
        MediaInfo {
            video_codec: Some(codec.into()),
            video_kbps: Some(kbps),
            ..Default::default()
        }
    }

    #[test]
    fn bitrates_follow_the_picture_and_the_source() {
        let any = MediaInfo::default();
        let k = |look, w, h, fps| kbps_for(look, Some((w, h)), Some(fps), &any);
        assert_eq!(k(Look::Standard, 1920, 1080, 30.0), 6500);
        assert_eq!(k(Look::High, 1920, 1080, 30.0), 10_500);
        // Upright or not is the same.
        assert_eq!(k(Look::Standard, 1080, 1920, 30.0), 6500);
        let hd = k(Look::Standard, 1280, 720, 30.0);
        assert!((3000..4000).contains(&hd), "{hd}");
        let small = k(Look::Standard, 640, 360, 30.0);
        assert!((1000..1500).contains(&small), "{small}");
        let uhd = k(Look::Standard, 3840, 2160, 30.0);
        assert!((18_000..22_000).contains(&uhd), "{uhd}");
        // Twice the frames is about half as much more; slow motion counts as 60.
        let fast = k(Look::Standard, 1920, 1080, 60.0);
        assert!((9000..10_500).contains(&fast), "{fast}");
        assert_eq!(k(Look::Standard, 1920, 1080, 240.0), fast);
        // A lean source isn't blown up, and newer codecs count for more.
        let full = |c: &str, kbps| {
            kbps_for(
                Look::Standard,
                Some((1920, 1080)),
                Some(30.0),
                &source(c, kbps),
            )
        };
        assert_eq!(full("h264", 1000), 1300);
        assert_eq!(full("hevc", 1000), 1800);
        assert_eq!(full("av1", 1000), 2200);
        assert_eq!(full("av1", 20_000), 6500);
        assert_eq!(full("av1", 20), 200);
        // Nothing known: like Full HD.
        assert_eq!(kbps_for(Look::Standard, None, None, &any), 6500);
    }

    #[test]
    fn only_the_encoders_own_failure_goes_on_to_the_next_way() {
        let way = H264::MediaCodec.ways()[0];
        let failed = |m: &str| VideoError::ToolFailed {
            tool: Tool::Ffmpeg,
            code: Some(1),
            message: m.into(),
        };
        assert!(way.refused(&failed(
            "[h264_mediacodec @ 0x7a] MediaCodec configure failed, Generic error in an external library\nError while opening encoder - maybe incorrect parameters such as bit_rate, rate, width or height."
        )));
        assert!(way.refused(&failed("Unknown encoder 'h264_mediacodec'")));
        assert!(!way.refused(&failed(
            "av_interleaved_write_frame(): No space left on device"
        )));
        assert!(!way.refused(&failed("in.mp4: Invalid data found when processing input")));
        assert!(!way.refused(&VideoError::Cancelled));
        // x264's errors are said as they are.
        assert!(!Way::default().refused(&failed("anything")));
    }
}
