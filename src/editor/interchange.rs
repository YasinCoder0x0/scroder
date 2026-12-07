//! Timeline interchange: CMX 3600 edit decision lists, which every
//! professional editor and finishing tool can read.

use std::fmt::Write as _;

/// One edit for the list.
pub struct EdlEvent {
    pub name: String,
    /// Source in and out, seconds.
    pub source_in: f64,
    pub source_out: f64,
    /// Record (sequence) in and out, seconds.
    pub record_in: f64,
    pub record_out: f64,
    /// "V", "A", "A2", "B" (video and audio) …
    pub track: String,
    pub speed: f64,
}

/// Non-drop-frame timecode at an integer frame rate.
fn timecode(seconds: f64, fps: u32) -> String {
    let fps = fps.max(1) as u64;
    let frames = (seconds.max(0.0) * fps as f64).round() as u64;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        frames / (fps * 3600),
        (frames / (fps * 60)) % 60,
        (frames / fps) % 60,
        frames % fps
    )
}

/// Reel names are limited to eight characters; the clip name goes in a
/// comment, which editors use to relink the media.
fn reel(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_uppercase();
    if cleaned.is_empty() {
        "AX".into()
    } else {
        cleaned
    }
}

pub fn to_edl(title: &str, events: &[EdlEvent], fps: u32) -> String {
    let mut out = format!("TITLE: {}\nFCM: NON-DROP FRAME\n\n", title.trim());
    let mut sorted: Vec<&EdlEvent> = events.iter().collect();
    sorted.sort_by(|a, b| {
        a.record_in
            .total_cmp(&b.record_in)
            .then_with(|| a.track.cmp(&b.track))
    });
    for (i, event) in sorted.iter().enumerate() {
        let _ = writeln!(
            out,
            "{:03}  {:<8} {:<5} C        {} {} {} {}",
            i + 1,
            reel(&event.name),
            event.track,
            timecode(event.source_in, fps),
            timecode(event.source_out, fps),
            timecode(event.record_in, fps),
            timecode(event.record_out, fps),
        );
        if (event.speed - 1.0).abs() > 1e-6 {
            // M2 records the playback speed in frames per second.
            let _ = writeln!(
                out,
                "M2   {:<8}       {:05.1}                {}",
                reel(&event.name),
                fps as f64 * event.speed,
                timecode(event.source_in, fps)
            );
        }
        let _ = writeln!(out, "* FROM CLIP NAME: {}\n", event.name);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_cmx3600_events_in_record_order() {
        let events = vec![
            EdlEvent {
                name: "b-roll.mp4".into(),
                source_in: 10.0,
                source_out: 12.0,
                record_in: 3.0,
                record_out: 5.0,
                track: "V".into(),
                speed: 1.0,
            },
            EdlEvent {
                name: "interview.mov".into(),
                source_in: 1.5,
                source_out: 4.5,
                record_in: 0.0,
                record_out: 3.0,
                track: "B".into(),
                speed: 2.0,
            },
        ];
        let edl = to_edl("My Cut", &events, 30);
        let lines: Vec<&str> = edl.lines().collect();
        assert_eq!(lines[0], "TITLE: My Cut");
        assert_eq!(lines[1], "FCM: NON-DROP FRAME");
        assert_eq!(
            lines[3],
            "001  INTERVIE B     C        00:00:01:15 00:00:04:15 00:00:00:00 00:00:03:00"
        );
        assert!(lines[4].starts_with("M2   INTERVIE       060.0"));
        assert_eq!(lines[5], "* FROM CLIP NAME: interview.mov");
        assert!(edl.contains(
            "002  BROLLMP4 V     C        00:00:10:00 00:00:12:00 00:00:03:00 00:00:05:00"
        ));
    }
}
