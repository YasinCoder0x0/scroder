//! Edits Scroder works out by itself: cutting the pauses out of a clip, and
//! chapter markers where the recording moved to another program.

use super::media::WAVE_RATE;
use super::{split_clip, Editor, Marker, MarkerColor, MIN_CLIP};

/// The shortest pause that is cut, in seconds.
const MIN_PAUSE: f64 = 0.7;
/// Sound kept on each side of a cut, in seconds.
const KEEP: f64 = 0.18;

/// The pauses in `wave` (peaks, [`WAVE_RATE`] per second) between source
/// seconds `start` and `end`, less [`KEEP`] at each side, in source seconds.
pub fn pauses(wave: &[f32], start: f64, end: f64) -> Vec<(f64, f64)> {
    if wave.is_empty() {
        return Vec::new();
    }
    let first = ((start * WAVE_RATE).floor().max(0.0) as usize).min(wave.len());
    let last = ((end * WAVE_RATE).ceil().max(0.0) as usize).min(wave.len());
    let part = &wave[first..last];
    if part.is_empty() {
        return Vec::new();
    }
    // Quiet is relative to how loud the clip is: a tenth of its loud parts
    // (−20 dB), within sensible bounds.
    let mut sorted: Vec<f32> = part.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let loud = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
    let quiet = (loud * 0.1).clamp(0.008, 0.06);
    let mut out = Vec::new();
    let mut run: Option<usize> = None;
    for (i, &peak) in part.iter().chain(std::iter::once(&f32::MAX)).enumerate() {
        match (peak < quiet, run) {
            (true, None) => run = Some(i),
            (false, Some(from)) => {
                let a = (first + from) as f64 / WAVE_RATE;
                let b = (first + i) as f64 / WAVE_RATE;
                // A pause at either end of the clip is cut to the edge.
                let a = if a <= start + 1e-6 { start } else { a + KEEP };
                let b = if b >= end - 1e-6 { end } else { b - KEEP };
                if b - a >= MIN_PAUSE - 2.0 * KEEP && b > a {
                    out.push((a.max(start), b.min(end)));
                }
                run = None;
            }
            _ => {}
        }
    }
    out
}

impl Editor {
    /// Cuts the pauses out of the selected clip and closes the gaps.
    pub(super) fn remove_pauses(&mut self) {
        let Some(index) = self.selected.and_then(|id| self.index_of(id)) else {
            self.notice = Some("Select a clip to remove its pauses.".into());
            return;
        };
        let clip = self.clips[index].clone();
        if self.clip_locked(&clip) {
            self.notice = Some("Unlock the clip's tracks to change it.".into());
            return;
        }
        let source = &self.sources[clip.source];
        if !source.info.as_ref().is_some_and(|i| i.has_audio) {
            self.notice = Some("This clip has no sound to find pauses in.".into());
            return;
        }
        if source.wave.is_empty() {
            self.notice = Some("Still reading the sound; try again in a moment.".into());
            return;
        }
        let cuts = pauses(&source.wave, clip.start, clip.end);
        if cuts.is_empty() {
            self.notice = Some("No pauses longer than 0.7 s in this clip.".into());
            return;
        }

        self.push_undo();
        let mut pieces = Vec::new();
        let mut rest = Some(clip.clone());
        for &(a, b) in &cuts {
            let Some(current) = rest.take() else {
                break;
            };
            // What comes before the pause.
            let after_start = if a - current.start >= MIN_CLIP {
                let id = self.new_id();
                let (keep, after) = split_clip(&current, a, id);
                pieces.push(keep);
                after
            } else {
                current
            };
            // What comes after it.
            rest = if after_start.end - b >= MIN_CLIP {
                let id = self.new_id();
                Some(split_clip(&after_start, b, id).1)
            } else {
                None
            };
        }
        pieces.extend(rest);
        if pieces.is_empty() {
            self.notice = Some("The clip is all pause; nothing was cut.".into());
            self.undo.pop();
            return;
        }
        // The first piece keeps the clip's identity, and the pieces follow
        // one another from where the clip started.
        pieces[0].id = clip.id;
        let mut at = clip.timeline_start;
        for piece in &mut pieces {
            piece.timeline_start = at;
            at += piece.len();
        }
        let removed = clip.len() - (at - clip.timeline_start);
        let count = pieces.len();
        self.clips.splice(index..=index, pieces);
        let first_new = index + count;
        let (v, a) = (clip.v_track, clip.a_track);
        // Later clips on the same tracks close up.
        let ids: Vec<u64> = self.clips[index..first_new].iter().map(|c| c.id).collect();
        let parts: Vec<(bool, bool)> = self
            .clips
            .iter()
            .map(|c| (self.clip_has_video(c), self.clip_has_audio(c)))
            .collect();
        for (c, (video, audio)) in self.clips.iter_mut().zip(parts) {
            if ids.contains(&c.id) || c.timeline_start < clip.timeline_end() - 1e-6 {
                continue;
            }
            if (video && c.v_track == v) || (audio && c.a_track == a) {
                c.timeline_start = (c.timeline_start - removed).max(0.0);
            }
        }
        self.selected = Some(clip.id);
        self.after_edit();
        self.notice = Some(format!(
            "Removed {} {}, {:.1} s in all.",
            cuts.len(),
            if cuts.len() == 1 { "pause" } else { "pauses" },
            removed
        ));
    }

    /// Adds a chapter marker wherever a recording moved to another program,
    /// named after it.
    pub(super) fn markers_from_apps(&mut self) {
        let mut found: Vec<(f64, String)> = Vec::new();
        for clip in &self.clips {
            let Some(log) = self
                .sources
                .get(clip.source)
                .and_then(|s| s.events.as_ref())
            else {
                continue;
            };
            for (t, app) in &log.apps {
                let t = *t as f64;
                if t < clip.start || t >= clip.end {
                    continue;
                }
                found.push((
                    clip.timeline_start + (t - clip.start) / clip.speed.max(0.01),
                    pretty_app(app),
                ));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        // One marker per visit: skip repeats and moments under 3 s apart.
        let mut kept: Vec<(f64, String)> = Vec::new();
        for (t, name) in found {
            match kept.last_mut() {
                Some(last) if last.1 == name => {}
                Some(last) if t - last.0 < 3.0 => *last = (last.0, name),
                _ => kept.push((t, name)),
            }
        }
        kept.retain(|(t, _)| !self.markers.iter().any(|m| (m.t - t).abs() < 0.5));
        if kept.is_empty() {
            self.notice = Some(
                "No program changes found. Chapters come from recordings made with Scroder.".into(),
            );
            return;
        }
        self.push_undo();
        let count = kept.len();
        for (t, name) in kept {
            self.markers.push(Marker {
                t,
                name,
                color: MarkerColor::Blue,
                duration: 0.0,
                notes: "Chapter".into(),
            });
        }
        self.markers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.dirty = true;
        self.notice = Some(format!(
            "Added {count} chapter {}. Export them as YouTube chapters from the Markers tab.",
            if count == 1 { "marker" } else { "markers" }
        ));
    }
}

/// "chrome" → "Chrome", "Code" stays.
fn pretty_app(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Program".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_long_pauses_and_keeps_a_little_sound() {
        let rate = WAVE_RATE as usize;
        // 2 s of sound, 2 s of quiet, 2 s of sound.
        let mut wave = vec![0.5f32; rate * 2];
        wave.extend(vec![0.001f32; rate * 2]);
        wave.extend(vec![0.5f32; rate * 2]);
        let cuts = pauses(&wave, 0.0, 6.0);
        assert_eq!(cuts.len(), 1);
        let (a, b) = cuts[0];
        assert!((a - (2.0 + KEEP)).abs() < 0.03, "{a}");
        assert!((b - (4.0 - KEEP)).abs() < 0.03, "{b}");
    }

    #[test]
    fn short_breaths_stay() {
        let rate = WAVE_RATE as usize;
        let mut wave = vec![0.5f32; rate];
        wave.extend(vec![0.001f32; rate / 4]);
        wave.extend(vec![0.5f32; rate]);
        assert!(pauses(&wave, 0.0, 2.25).is_empty());
    }

    #[test]
    fn quiet_at_the_start_is_cut_to_the_edge() {
        let rate = WAVE_RATE as usize;
        let mut wave = vec![0.001f32; rate * 2];
        wave.extend(vec![0.5f32; rate * 2]);
        let cuts = pauses(&wave, 0.0, 4.0);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].0, 0.0);
    }
}
