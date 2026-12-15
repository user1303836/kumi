//! A goal as a checklist, not one score: targets (a loudness, a ceiling), a reference per dimension (tonal balance,
//! dynamics, the low end), problems to clear, and guards that mustn't get worse (punch, pumping, distortion,
//! clipping). Every gap is measured on one scale, in just-noticeable steps, so the biggest is fixed first; a change
//! stays only if its target improved and nothing else got audibly worse.

use super::{
    detect::{self, hertz, Problem, ProblemKind},
    effects,
    embed::{self, averaged as average},
    fit::{response, Band, Shape},
    measure::{fine_hz, percentile, Heard, Measures, FINE_BINS, THIRDS},
    sound,
};
use kumi_types::daw::{with_article, DawProfile};
use serde::{Deserialize, Serialize};

/// The regions tonal balance is judged in: third-octave bands, first to last.
pub const REGIONS: [(&str, usize, usize); 8] = [
    ("sub", 0, 4),
    ("bass", 5, 8),
    ("low mids", 9, 12),
    ("mids", 13, 16),
    ("upper mids", 17, 20),
    ("presence", 21, 24),
    ("brilliance", 25, 27),
    ("air", 28, 30),
];

/// A region's share of the whole, dB, from a balance (each band's share in dB).
pub fn region_level(balance: &[f64], region: usize) -> f64 {
    let (_, from, to) = REGIONS[region];
    10. * balance[from..=to].iter().map(|db| 10f64.powf(db / 10.)).sum::<f64>().max(1e-12).log10()
}

/// What a reference sounds like, measured: each region's level and the range it moves in, and its dynamics, width
/// and low end. One track's range is how its own loud moments vary; several tracks' (later) is how they differ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub tracks: usize,
    pub regions: Vec<Spread>,
    pub integrated: Option<Spread>,
    pub plr: Option<Spread>,
    pub crest: Option<Spread>,
    pub low_width: Option<Spread>,
    pub tilt: Spread,
    /// How far its quiet and loud stretches lie apart (loudness range, LU): the song's contrast between sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Spread>,
    /// A sound's own: its attack and decay (ms), where it settles (dB under its peak), brightness (Hz) and noisiness
    /// (dB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decay: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sustain: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centroid: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise: Option<Spread>,
    /// The rest of a sound's measures: its pitch drop, modulation, width, top, noise floor, warmth, tail and crackle.
    #[serde(default, skip_serializing_if = "SoundProfile::is_empty")]
    pub sound: SoundProfile,
    /// How it sounds to the style model (CLAP, unit length; several tracks' averaged), when it was heard by one, and
    /// how far its tracks lie from that (their typical distance: "in the style" is within it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibe: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibe_spread: Option<f64>,
    /// Which style model heard it (`embed::style_id`): its vibe compares only with a listen the same model heard. None
    /// for a vibe kept before models were recorded, which compares with nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vibe_model: Option<String>,
    /// How its effects sound to the effects model (AFx-Rep: mid and side, each unit length).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Vec<f32>>,
    /// The music in it, beyond the mix: its tempo (beats a minute), its key ("A minor"; several tracks', the commonest),
    /// how busy it is (onsets a bar of four beats) and its groove. For the brief and the model, not the judge's targets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busyness: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groove: Option<Groove>,
}

/// How a track grooves: its swing as the ratio of a pair of steps (1 straight, 2 a triplet's lilt), and how far it sits
/// ahead (−) of or behind (+) the beat, ms.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Groove {
    pub swing_ratio: Spread,
    pub push_ms: Spread,
}

/// A sound's measures beyond its envelope and tone, each with its range.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_drop: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulation: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_floor: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmth: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crackle: Option<Spread>,
    /// Its effects: a reverb's decay time (s) and how much its tail darkens (octaves), its echoes' time (ms) and fall
    /// (dB a repeat), how far it swings (dB), how far its brightness sweeps (octaves), its tail's share (%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decay_time: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darkening: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_time: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_falls: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swing: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep: Option<Spread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_share: Option<Spread>,
    /// Its pumping (dB), as the mix guard reads it: a sound goal's guard may move toward it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pumping: Option<Spread>,
    /// Each hit's waveform crest (dB): a sound goal's punch guard may move toward it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_crest: Option<Spread>,
}

impl SoundProfile {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    /// One sound's, with a step either side.
    pub fn of(heard: &Heard) -> Self {
        let m = &heard.measures;
        let fx = effects::effects(heard, None, None);
        Self {
            pitch_drop: m.pitch_drop.map(|value| Spread::point(value, 0.5)),
            modulation: m.modulation.map(|value| Spread::point(value, (value * 0.1).max(0.25))),
            width: sound::width(heard).map(|value| Spread::point(value, 2.)),
            // kHz, half a third-octave either side: a band brighter or darker is heard.
            bandwidth: sound::bandwidth(heard).map(|hz| {
                let khz = hz / 1000.;
                Spread { mid: round2(khz), low: round2(khz * 2f64.powf(-1. / 6.)), high: round2(khz * 2f64.powf(1. / 6.)) }
            }),
            noise_floor: sound::noise_floor(heard).map(|value| Spread::point(value, 3.)),
            warmth: sound::harmonics(heard).map(|harmonics| Spread::point(harmonics.warmth, 2.)),
            tail: sound::tail(heard).map(|value| Spread::point(value, 3.)),
            crackle: Some(Spread::point(m.crackle, 2.)),
            decay_time: fx.decay_time.map(|value| Spread::point(value, (value * 0.1).max(0.05))),
            darkening: fx.darkening.map(|value| Spread::point(value, 0.25)),
            echo_time: fx.echo.map(|echo| Spread::point(echo.ms, (echo.ms * 0.03).max(5.))),
            // No echoes is a fall of 60 dB, and no modulation a swing of 0 dB: a dry reference asks for a delay to go.
            echo_falls: effects::echo_falls(heard).map(|falls| Spread::point(falls, 1.5)),
            swing: fx.swing.map(|value| Spread::point(value, 1.)),
            sweep: fx.sweep.map(|value| Spread::point(value, 0.25)),
            tail_share: fx.tail_share.map(|value| Spread::point(value, 5.)),
            pumping: m.pumping.map(|value| Spread::point(value, 1.)),
            hit_crest: m.hit_crest.map(|value| Spread::point(value, 2.)),
        }
    }
}

/// A measure's typical value and the range it keeps to (the 20th to 80th percentile).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    pub mid: f64,
    pub low: f64,
    pub high: f64,
}
impl Spread {
    pub fn point(value: f64, half: f64) -> Self {
        Self { mid: value, low: value - half, high: value + half }
    }

    /// The same per-quantity aggregation used by `Profile::combine`. Missing members are omitted by the caller,
    /// never replaced with a floor; the minimum half-width is a tolerance, not a confidence interval.
    pub fn combine(spreads: Vec<Spread>) -> Option<Spread> {
        if spreads.is_empty() {
            return None;
        }
        let mut mids: Vec<f64> = spreads.iter().map(|spread| spread.mid).collect();
        mids.sort_by(f64::total_cmp);
        let (low, high) = if mids.len() >= 5 { (percentile(&mids, 0.1), percentile(&mids, 0.9)) } else { (mids[0], mids[mids.len() - 1]) };
        // At least as wide as a typical track's own range.
        let mut halves: Vec<f64> = spreads.iter().map(|spread| (spread.high - spread.low) / 2.).collect();
        halves.sort_by(f64::total_cmp);
        let half = percentile(&halves, 0.5);
        let mid = percentile(&mids, 0.5);
        Some(Spread { mid: round1(mid), low: round1(low.min(mid - half)), high: round1(high.max(mid + half)) })
    }
}

impl Profile {
    /// One reference track's profile: its regions' levels over its loud frames, at least ±1 dB wide.
    pub fn of(name: &str, heard: &Heard) -> Self {
        let frames = &heard.frames;
        let mut levels: Vec<f64> = frames.level.iter().map(|level| *level as f64).collect();
        levels.sort_by(f64::total_cmp);
        let loud = if levels.is_empty() { 0. } else { percentile(&levels, 0.95) - 15. };
        let regions = (0..REGIONS.len())
            .map(|region| {
                let (_, from, to) = REGIONS[region];
                let mut shares: Vec<f64> = (0..frames.mid.len())
                    .filter(|frame| frames.level[*frame] as f64 >= loud)
                    .map(|frame| {
                        let total: f64 = (0..31).map(|band| (frames.mid[frame][band] + frames.side[frame][band]) as f64).sum();
                        let part: f64 = (from..=to).map(|band| (frames.mid[frame][band] + frames.side[frame][band]) as f64).sum();
                        10. * ((part + 1e-20) / (total + 1e-20)).log10()
                    })
                    .collect();
                shares.sort_by(f64::total_cmp);
                let mid = region_level(&heard.measures.balance, region);
                if shares.len() < 5 {
                    return Spread::point(mid, 1.5);
                }
                let (low, high) = (percentile(&shares, 0.2), percentile(&shares, 0.8));
                // Centered on the whole's level, as wide as its loud moments vary.
                let half = ((high - low) / 2.).clamp(1., 4.);
                Spread::point(round1(mid), half)
            })
            .collect();
        let m = &heard.measures;
        let musical = crate::musical::of(heard);
        Self {
            name: name.into(),
            tracks: 1,
            regions,
            integrated: m.integrated.map(|value| Spread::point(value, 1.)),
            plr: m.plr.map(|value| Spread::point(value, 1.5)),
            crest: m.crest.map(|value| Spread::point(value, 1.5)),
            low_width: m.low_width.map(|value| Spread::point(value, 4.)),
            tilt: Spread::point(m.tilt, 0.5),
            range: m.range.map(|value| Spread::point(value, 1.5)),
            // A step either side: a fifth of an attack or decay, two dB, a sixth of an octave of brightness.
            attack: m.attack.map(|value| Spread::point(value, (value * 0.2).max(2.))),
            decay: m.decay.map(|value| Spread::point(value, (value * 0.15).max(10.))),
            sustain: m.sustain.map(|value| Spread::point(value, 2.)),
            centroid: m.centroid.map(|value| Spread::point(value, value * 0.12)),
            noise: m.noise.map(|value| Spread::point(value, 2.)),
            sound: SoundProfile::of(heard),
            vibe: heard.embedding.as_ref().and_then(|embedding| embedding.vibe.clone()),
            vibe_spread: None,
            vibe_model: heard
                .embedding
                .as_ref()
                .filter(|embedding| embedding.vibe.is_some())
                .and_then(|embedding| embedding.vibe_model.clone()),
            effects: heard.embedding.as_ref().and_then(|embedding| embedding.effects.clone()),
            tempo: musical.tempo.map(|bpm| Spread::point(round1(bpm), 1.)),
            key: musical.key,
            busyness: musical.busyness.map(|onsets| Spread::point(round1(onsets), (onsets * 0.15).max(1.))),
            groove: musical.groove.map(|feel| Groove {
                swing_ratio: Spread::point(round2(feel.swing_ratio), 0.1),
                push_ms: Spread::point(round1(feel.push_ms), 5.),
            }),
        }
    }

    /// Several tracks' profile: each measure's middle across them and the range they keep to, from the 10th to the
    /// 90th percentile of the tracks (with few tracks, from the lowest to the highest, never narrower than one
    /// track's own range). "In the style" is inside it.
    pub fn combine(name: &str, tracks: &[Profile]) -> Option<Profile> {
        let first = tracks.first()?;
        if tracks.len() == 1 {
            return Some(Profile { name: name.into(), ..first.clone() });
        }
        let pick = |get: &dyn Fn(&Profile) -> Option<Spread>| Spread::combine(tracks.iter().filter_map(get).collect());
        // The tracks' vibes are averaged only when one model heard them all: one model's numbers aren't another's.
        let vibe_model = tracks.iter().find(|track| track.vibe.is_some()).and_then(|track| track.vibe_model.clone());
        let one_model = vibe_model.is_some() && tracks.iter().all(|track| track.vibe.is_none() || track.vibe_model == vibe_model);
        let vibe = average(&tracks.iter().filter(|_| one_model).filter_map(|track| track.vibe.clone()).collect::<Vec<_>>());
        Some(Profile {
            name: name.into(),
            tracks: tracks.iter().map(|track| track.tracks).sum(),
            regions: (0..first.regions.len()).filter_map(|region| pick(&|track| track.regions.get(region).copied())).collect(),
            integrated: pick(&|track| track.integrated),
            plr: pick(&|track| track.plr),
            crest: pick(&|track| track.crest),
            low_width: pick(&|track| track.low_width),
            tilt: pick(&|track| Some(track.tilt)).unwrap_or(first.tilt),
            range: pick(&|track| track.range),
            attack: pick(&|track| track.attack),
            decay: pick(&|track| track.decay),
            sustain: pick(&|track| track.sustain),
            centroid: pick(&|track| track.centroid),
            noise: pick(&|track| track.noise),
            sound: SoundProfile {
                pitch_drop: pick(&|track| track.sound.pitch_drop),
                modulation: pick(&|track| track.sound.modulation),
                width: pick(&|track| track.sound.width),
                bandwidth: pick(&|track| track.sound.bandwidth),
                noise_floor: pick(&|track| track.sound.noise_floor),
                warmth: pick(&|track| track.sound.warmth),
                tail: pick(&|track| track.sound.tail),
                crackle: pick(&|track| track.sound.crackle),
                decay_time: pick(&|track| track.sound.decay_time),
                darkening: pick(&|track| track.sound.darkening),
                echo_time: pick(&|track| track.sound.echo_time),
                echo_falls: pick(&|track| track.sound.echo_falls),
                swing: pick(&|track| track.sound.swing),
                sweep: pick(&|track| track.sound.sweep),
                tail_share: pick(&|track| track.sound.tail_share),
                pumping: pick(&|track| track.sound.pumping),
                hit_crest: pick(&|track| track.sound.hit_crest),
            },
            vibe: vibe.clone(),
            vibe_spread: vibe.as_ref().and_then(|centre| {
                let mut far: Vec<f64> = tracks.iter().filter_map(|track| embed::distance(track.vibe.as_deref()?, centre)).collect();
                far.sort_by(f64::total_cmp);
                (!far.is_empty()).then(|| round2(percentile(&far, 0.5)))
            }),
            vibe_model: vibe_model.filter(|_| vibe.is_some()),
            effects: average(&tracks.iter().filter_map(|track| track.effects.clone()).collect::<Vec<_>>()),
            tempo: pick(&|track| track.tempo),
            key: commonest(tracks.iter().filter_map(|track| track.key.as_deref())),
            busyness: pick(&|track| track.busyness),
            groove: match (
                pick(&|track| track.groove.map(|groove| groove.swing_ratio)),
                pick(&|track| track.groove.map(|groove| groove.push_ms)),
            ) {
                (Some(swing_ratio), Some(push_ms)) => Some(Groove { swing_ratio, push_ms }),
                _ => None,
            },
        })
    }
}

/// The key most tracks are in (of equals, the first named).
fn commonest<'a>(keys: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = vec![];
    for key in keys {
        match counts.iter_mut().find(|(known, _)| *known == key) {
            Some((_, count)) => *count += 1,
            None => counts.push((key, 1)),
        }
    }
    counts
        .iter()
        .fold(None, |best: Option<(&str, usize)>, (key, count)| match best {
            Some((_, most)) if most >= *count => best,
            _ => Some((key, *count)),
        })
        .map(|(key, _)| key.to_string())
}

/// What a goal asks: explicit targets, a reference, the problems to clear and the element that must cut through.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub true_peak: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Profile>,
    /// Clear what the detectors find (on unless the goal says otherwise).
    #[serde(default = "yes")]
    pub problems: bool,
    /// The element that must cut through the rest (masking is measured against it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<Explicit>,
    /// A single sound against a reference sound: its envelope, brightness and noisiness are on the checklist too.
    #[serde(default)]
    pub sound: bool,
}
fn yes() -> bool {
    true
}

/// An explicit number the producer gave: "crest at least 9 dB", "58% swing" (later).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Explicit {
    pub measure: Quantity,
    pub target: Target,
}

/// What an item reads from a listen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Quantity {
    Integrated,
    TruePeak,
    Plr,
    Psr,
    Range,
    Crest,
    /// Each hit's waveform crest (`Measures::hit_crest`).
    HitCrest,
    Pumping,
    Distortion,
    LowWidth,
    Rumble,
    Clipped,
    Tilt,
    Attack,
    Decay,
    Sustain,
    Centroid,
    Noise,
    PitchDrop,
    Modulation,
    Width,
    Bandwidth,
    NoiseFloor,
    Warmth,
    Tail,
    Crackle,
    DecayTime,
    Darkening,
    EchoTime,
    EchoFalls,
    Swing,
    Sweep,
    TailShare,
    /// How far it sounds from a reference to the style model (CLAP): 0 alike, 1 unrelated.
    Vibe {
        to: Vec<f32>,
    },
    /// How far its effects sound from a reference's to the effects model (AFx-Rep).
    EffectStyle {
        to: Vec<f32>,
    },
    Region {
        region: usize,
    },
    /// A problem's excess where it was found (dB over its local level, or under the others for masking).
    Problem {
        problem: ProblemKind,
        low: f64,
        high: f64,
        steady: bool,
        focus: Option<String>,
    },
}

impl Quantity {
    /// Predict the whole stretch from the excerpt's change. Masking is a percentage, other problems are measured in dB.
    pub fn moved(&self, whole: f64, before: f64, after: f64) -> f64 {
        let moved = whole + (after - before);
        match self {
            Quantity::Problem { problem: ProblemKind::Masking, .. } => moved.clamp(0., 100.),
            Quantity::Clipped | Quantity::Problem { .. } => moved.max(0.),
            _ => moved,
        }
    }

    /// A sound's own measure or an effect's (a sound goal's): each can go unread on its own while the rest is heard.
    /// Not the punch at each hit, which reads whenever there's sound (with no hits, off its louder stretches): one
    /// that's gone is lost, so the guard holds when a change flattens the sound.
    pub fn of_sound(&self) -> bool {
        matches!(
            self,
            Quantity::Attack
                | Quantity::Decay
                | Quantity::Sustain
                | Quantity::Centroid
                | Quantity::Noise
                | Quantity::PitchDrop
                | Quantity::Modulation
                | Quantity::Width
                | Quantity::Bandwidth
                | Quantity::NoiseFloor
                | Quantity::Warmth
                | Quantity::Tail
                | Quantity::Crackle
                | Quantity::DecayTime
                | Quantity::Darkening
                | Quantity::EchoTime
                | Quantity::EchoFalls
                | Quantity::Swing
                | Quantity::Sweep
                | Quantity::TailShare
        )
    }
}

/// Where an item should be.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Target {
    /// Within `within` of a value.
    Exactly {
        value: f64,
        within: f64,
    },
    AtMost {
        value: f64,
    },
    AtLeast {
        value: f64,
    },
    Between {
        low: f64,
        high: f64,
    },
    /// A guard: wherever it is, it mustn't get worse (higher, for these).
    NoHigher,
    /// A guard that mustn't get lower (punch).
    NoLower,
    /// A guard in a sound goal: it may rise toward the reference's own range, up to `value` (its top), but no higher
    /// than that or than where it was. Adding the reference's effect moves it toward the reference, which isn't worse.
    NoHigherThan {
        value: f64,
    },
    /// Likewise downward, to `value` (the bottom of the reference's range).
    NoLowerThan {
        value: f64,
    },
    /// Held where it was at the run's first listen, `value` (a sound goal's loudness: a sample's level says nothing
    /// about the sound's).
    Kept {
        value: f64,
    },
}

impl Target {
    /// A guard's direction (true when higher is worse) and how far it may go that way before a change counts against
    /// it: where it was, or as far as the reference's own range reaches.
    fn limit(&self, was: f64) -> Option<(bool, f64)> {
        match *self {
            Target::NoHigher => Some((true, was)),
            Target::NoHigherThan { value } => Some((true, was.max(value))),
            Target::NoLower => Some((false, was)),
            Target::NoLowerThan { value } => Some((false, was.min(value))),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Something asked for (a loudness, a ceiling, an explicit number).
    Target,
    /// A reference's dimension.
    Reference,
    /// A problem to clear.
    Problem,
    /// Mustn't get audibly worse.
    Guard,
}

/// One line of the checklist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub label: String,
    pub role: Role,
    pub unit: String,
    pub quantity: Quantity,
    pub target: Target,
    /// One just-noticeable step, in the unit.
    pub jnd: f64,
    /// What it calls for when it's off (from a detector), for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Item {
    /// Where a knob turned for it should take it, and the range that meets it: up to three steps under a ceiling
    /// (further under is processing for nothing), aiming a step under so the next round has room. None for a guard.
    pub fn aim(&self) -> Option<(f64, (f64, f64))> {
        match self.target {
            Target::Exactly { value, within } => Some((value, (value - within * 0.8, value + within * 0.8))),
            Target::AtMost { value } => Some((value - self.jnd, (value - self.jnd * 3., value))),
            Target::AtLeast { value } => Some((value + self.jnd, (value, value + self.jnd * 3.))),
            Target::Between { low, high } => Some(((low + high) / 2., (low + (high - low) * 0.1, high - (high - low) * 0.1))),
            Target::NoHigher | Target::NoLower | Target::NoHigherThan { .. } | Target::NoLowerThan { .. } | Target::Kept { .. } => None,
        }
    }
    /// How far off target a value is, in just-noticeable steps (0 within tolerance).
    pub fn gap(&self, value: Option<f64>) -> f64 {
        let Some(value) = value else { return 0. };
        let off = match self.target {
            Target::Exactly { value: target, within } => ((value - target).abs() - within).max(0.),
            Target::AtMost { value: limit } => (value - limit).max(0.),
            Target::AtLeast { value: limit } => (limit - value).max(0.),
            Target::Between { low, high } => (low - value).max(value - high).max(0.),
            Target::NoHigher | Target::NoLower | Target::NoHigherThan { .. } | Target::NoLowerThan { .. } | Target::Kept { .. } => 0.,
        };
        off / self.jnd
    }
    /// The target in words.
    pub fn wanted(&self) -> String {
        let unit = if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) };
        match self.target {
            Target::Exactly { value, within } => format!("{}{unit} ±{}", number(value), number(within)),
            Target::AtMost { value } => format!("≤ {}{unit}", number(value)),
            Target::AtLeast { value } => format!("≥ {}{unit}", number(value)),
            Target::Between { low, high } => format!("{} to {}{unit}", number(low), number(high)),
            Target::NoHigher => "no higher".into(),
            Target::NoLower => "no lower".into(),
            Target::NoHigherThan { value } => format!("no higher than it was or the reference's {}{unit}", number(value)),
            Target::NoLowerThan { value } => format!("no lower than it was or the reference's {}{unit}", number(value)),
            Target::Kept { value } => format!("where it was, {}{unit}", number(value)),
        }
    }
}

/// The checklist a goal makes against what was heard first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checklist {
    pub items: Vec<Item>,
}

impl Checklist {
    /// The fixes it names, in the DAW's words. Live's are what they were.
    pub fn in_words(&mut self, profile: &DawProfile) {
        for item in &mut self.items {
            if let Some(fix) = item.fix.take() {
                item.fix = Some(detect::fix_in_words(&fix, profile).replace(
                    "an EQ Eight toward the reference's shape",
                    &format!("{} toward the reference's shape", with_article(profile.vocab.eq)),
                ));
            }
        }
    }

    /// The goal's targets and reference, the problems found in the first listen (and in the focus element against
    /// the mix), and the guards.
    pub fn new(goal: &Goal, heard: &Heard, problems: &[Problem]) -> Self {
        let mut items = vec![];
        let reference = goal.reference.as_ref();
        if let Some(value) = goal.loudness {
            items.push(item(
                "loudness",
                "Loudness",
                Role::Target,
                "LUFS",
                Quantity::Integrated,
                Target::Exactly { value, within: 0.5 },
                1.,
            ));
        } else if let Some(spread) = reference.and_then(|r| r.integrated).filter(|_| !goal.sound) {
            // A sound's reference is a sample, whose level says nothing about how loud the sound plays: a sound goal
            // holds the track's loudness where it was instead (a guard, below).
            items.push(item(
                "loudness",
                "Loudness, as the reference",
                Role::Reference,
                "LUFS",
                Quantity::Integrated,
                Target::Exactly { value: spread.mid, within: 0.5 },
                1.,
            ));
        }
        if let Some(value) = goal.true_peak {
            items.push(item("true peak", "True peak", Role::Target, "dBTP", Quantity::TruePeak, Target::AtMost { value }, 0.2));
        }
        if let Some(reference) = reference {
            for (region, spread) in reference.regions.iter().enumerate() {
                let name = REGIONS[region].0;
                items.push(item(
                    &format!("balance {name}"),
                    &format!("{} against the reference", capital(name)),
                    Role::Reference,
                    "dB",
                    Quantity::Region { region },
                    Target::Between { low: round1(spread.low), high: round1(spread.high) },
                    1.,
                ));
            }
            if let Some(spread) = reference.plr {
                items.push(item(
                    "dynamics",
                    "Dynamics (peak to loudness), as the reference",
                    Role::Reference,
                    "dB",
                    Quantity::Plr,
                    Target::Between { low: round1(spread.low), high: round1(spread.high) },
                    1.,
                ));
            }
            if let Some(spread) = reference.low_width {
                items.push(item(
                    "low width",
                    "Stereo below 120 Hz, as the reference",
                    Role::Reference,
                    "dB",
                    Quantity::LowWidth,
                    Target::AtMost { value: round1(spread.high.max(-20.)) },
                    2.,
                ));
            }
            // A sound against a sound: its envelope and tone.
            if goal.sound {
                let sound = [
                    ("attack", "Attack, as the reference", "ms", Quantity::Attack, reference.attack, 0.2, 2.),
                    ("decay", "Decay, as the reference", "ms", Quantity::Decay, reference.decay, 0.15, 10.),
                    ("sustain", "Where it settles, as the reference", "dB", Quantity::Sustain, reference.sustain, 0., 2.),
                    ("brightness", "Brightness (centroid), as the reference", "Hz", Quantity::Centroid, reference.centroid, 0.12, 50.),
                    ("noisiness", "Noisiness, as the reference", "dB", Quantity::Noise, reference.noise, 0., 2.),
                    ("pitch drop", "Pitch drop, as the reference", "st", Quantity::PitchDrop, reference.sound.pitch_drop, 0., 0.5),
                    ("modulation", "Modulation rate, as the reference", "Hz", Quantity::Modulation, reference.sound.modulation, 0.1, 0.25),
                    ("width", "Width, as the reference", "dB", Quantity::Width, reference.sound.width, 0., 2.),
                    (
                        "top",
                        "Top (bandwidth, octaves over 1 kHz: 3 is 8 kHz), as the reference",
                        "oct",
                        Quantity::Bandwidth,
                        reference.sound.bandwidth.map(|khz| Spread {
                            mid: octaves(khz.mid),
                            low: octaves(khz.low),
                            high: octaves(khz.high),
                        }),
                        0.,
                        1. / 3.,
                    ),
                    ("noise floor", "Noise floor, as the reference", "dB", Quantity::NoiseFloor, reference.sound.noise_floor, 0., 3.),
                    ("warmth", "Warmth (2nd and 3rd harmonics), as the reference", "dB", Quantity::Warmth, reference.sound.warmth, 0., 2.),
                    ("tail", "Tail (300 ms after a hit), as the reference", "dB", Quantity::Tail, reference.sound.tail, 0., 3.),
                    ("crackle", "Crackle, as the reference", "/s", Quantity::Crackle, reference.sound.crackle, 0., 2.),
                    (
                        "decay time",
                        "Decay time (a reverb's RT60), as the reference",
                        "s",
                        Quantity::DecayTime,
                        reference.sound.decay_time,
                        0.1,
                        0.05,
                    ),
                    (
                        "tail darkening",
                        "How much its tail darkens, as the reference",
                        "oct",
                        Quantity::Darkening,
                        reference.sound.darkening,
                        0.,
                        0.25,
                    ),
                    ("echo time", "Echo time, as the reference", "ms", Quantity::EchoTime, reference.sound.echo_time, 0.03, 5.),
                    (
                        "echo fall",
                        "How far each echo falls, as the reference",
                        "dB",
                        Quantity::EchoFalls,
                        reference.sound.echo_falls,
                        0.,
                        1.5,
                    ),
                    (
                        "swing",
                        "How far it swings (modulation depth), as the reference",
                        "dB",
                        Quantity::Swing,
                        reference.sound.swing,
                        0.,
                        1.,
                    ),
                    ("sweep", "How far its brightness moves, as the reference", "oct", Quantity::Sweep, reference.sound.sweep, 0., 0.25),
                    (
                        "tail share",
                        "Its tail's share of its energy (wet against dry), as the reference",
                        "%",
                        Quantity::TailShare,
                        reference.sound.tail_share,
                        0.,
                        5.,
                    ),
                ];
                for (id, label, unit, quantity, spread, share, least) in sound {
                    let Some(spread) = spread else { continue };
                    // Seconds and octaves move in steps under a tenth.
                    let round = if matches!(unit, "s" | "oct") { round2 } else { round1 };
                    items.push(item(
                        id,
                        label,
                        Role::Reference,
                        unit,
                        quantity,
                        Target::Between { low: round(spread.low), high: round(spread.high) },
                        (spread.mid.abs() * share).max(least),
                    ));
                }
            }
            // What the measures miss, to the learned models: a change mustn't move it further from the reference's style
            // and vibe (CLAP), nor a sound's effects further from the reference sound's (AFx-Rep). Guards, not targets: no
            // one knob moves them, but a change that drifts away is caught. Only once the models heard this listen.
            let models = heard.embedding.as_ref();
            // Only like with like: a vibe the listen's model didn't make (another model, or one not recorded) says
            // nothing of how far this listen is from it.
            let same_model = reference.vibe_model.is_some() && models.is_some_and(|heard| heard.vibe_model == reference.vibe_model);
            if let (Some(to), true) = (reference.vibe.clone(), same_model && models.is_some_and(|heard| heard.vibe.is_some())) {
                // A step is half how far the reference's own tracks lie from their style, when it's known.
                let step = reference.vibe_spread.map_or(0.03, |spread| round2((spread / 2.).clamp(0.02, 0.1)));
                items.push(item(
                    "vibe",
                    "Style and vibe (no further from the reference)",
                    Role::Guard,
                    "",
                    Quantity::Vibe { to },
                    Target::NoHigher,
                    step,
                ));
            }
            if let (Some(to), true) =
                (reference.effects.clone().filter(|_| goal.sound), models.is_some_and(|heard| heard.effects.is_some()))
            {
                items.push(item(
                    "effect style",
                    "Its effects (no further from the reference's)",
                    Role::Guard,
                    "",
                    Quantity::EffectStyle { to },
                    Target::NoHigher,
                    0.03,
                ));
            }
            // Its form's contrast: how far the quiet and the loud sections lie apart.
            if let Some(spread) = reference.range.filter(|_| heard.measures.range.is_some()) {
                items.push(item(
                    "range",
                    "Contrast between sections (loudness range), as the reference",
                    Role::Reference,
                    "LU",
                    Quantity::Range,
                    Target::Between { low: round1(spread.low), high: round1(spread.high) },
                    1.,
                ));
            }
        }
        // A number the producer gave is theirs: it takes the place of the reference's for the same measure, and says so.
        for explicit in &goal.targets {
            let (id, label, unit, jnd) = describe(&explicit.measure);
            let mut asked = item(&id, &label, Role::Target, unit, explicit.measure.clone(), explicit.target, jnd);
            match items.iter().position(|item| item.id == id) {
                Some(at) if items[at].role == Role::Reference => {
                    asked.label = format!("{label}, as asked (in place of the reference's {})", items[at].wanted());
                    items[at] = asked;
                }
                Some(_) => {}
                None => items.push(asked),
            }
        }
        if goal.problems {
            for problem in problems {
                if items.iter().any(|item| item.id == problem.id) {
                    continue;
                }
                let added = match problem.kind {
                    ProblemKind::Harshness | ProblemKind::Resonance => {
                        let [low, high] = problem.hz.unwrap_or([0., 0.]);
                        let steady = problem.steady.unwrap_or(true);
                        // A steady peak in a whole mix may be the music's own (a held note, a drone): taken down to
                        // where it stops sticking out, not flattened. A found peak asks for 3 dB less (a fix you hear)
                        // or the limit, whichever is higher: music has peaks, and a checklist nobody can finish
                        // helps nobody.
                        // Measured as the checklist reads it (over all the loud frames, not only the ones it flared
                        // in): one already under its limit that way isn't worth a round.
                        let limit: f64 = if steady { 6. } else { 3. };
                        let now = region_excess(heard, low, high, steady);
                        (now > limit).then(|| {
                            (
                                Quantity::Problem { problem: problem.kind, low, high, steady, focus: None },
                                Target::AtMost { value: round1(limit.max(now - 3.)) },
                                1.,
                                "dB",
                            )
                        })
                    }
                    ProblemKind::StereoLows if !items.iter().any(|item| item.id == "low width") => {
                        Some((Quantity::LowWidth, Target::AtMost { value: -20. }, 2., "dB"))
                    }
                    ProblemKind::Rumble => Some((Quantity::Rumble, Target::AtMost { value: -15. }, 2., "dB")),
                    ProblemKind::LoudNote => {
                        let [low, high] = problem.hz.unwrap_or([0., 0.]);
                        Some((
                            Quantity::Problem { problem: problem.kind, low, high, steady: false, focus: None },
                            Target::AtMost { value: 2. },
                            1.,
                            "dB",
                        ))
                    }
                    ProblemKind::Masking => {
                        let [low, high] = problem.hz.unwrap_or([0., 0.]);
                        // The share of the time it plays that it's buried, in percent.
                        Some((
                            Quantity::Problem { problem: problem.kind, low, high, steady: true, focus: goal.focus.clone() },
                            Target::AtMost { value: 10. },
                            5.,
                            "%",
                        ))
                    }
                    _ => None,
                };
                if let Some((quantity, target, jnd, unit)) = added {
                    let steady = matches!(
                        quantity,
                        Quantity::Problem { problem: ProblemKind::Resonance | ProblemKind::Harshness, steady: true, .. }
                    );
                    let mut added = item(&problem.id, &capital(&problem.id), Role::Problem, unit, quantity, target, jnd);
                    added.fix =
                        Some(if steady { format!("{} (tune with how: fit calculates the cut)", problem.fix) } else { problem.fix.clone() });
                    items.push(added);
                }
            }
        }
        for added in items.iter_mut() {
            added.fix = added.fix.take().or_else(|| match added.quantity {
                Quantity::Integrated => Some("the last limiter's gain, homed in (tune with how: home, knobs [\"limiter gain\"])".into()),
                Quantity::TruePeak => {
                    Some("a true-peak limiter last, its ceiling under the target (tune with how: home, knobs [\"ceiling\"])".into())
                }
                Quantity::Region { .. } => Some("an EQ Eight toward the reference's shape (tune with how: fit)".into()),
                _ => None,
            });
        }
        // The guards: punch, pumping, distortion and clipping mustn't get audibly worse. In a sound goal, moving toward
        // the reference sound's own punch or pumping isn't worse (its reverb lowers punch toward the reference's);
        // going past the reference's range is. A sound goal has no distortion guard: a sound's loudest moments are its
        // hits and its middling ones their tails, so how much brighter the first are reads its tail's darkness (an
        // item of its own) rather than distortion, and a longer tail reads as more. Clipping, and the sound's own
        // warmth and crackle, stay.
        let sounds = reference.filter(|_| goal.sound);
        let toward = |spread: Option<Spread>, higher: bool| match (spread, higher) {
            (Some(spread), true) => Target::NoHigherThan { value: round1(spread.high) },
            (Some(spread), false) => Target::NoLowerThan { value: round1(spread.low) },
            (None, true) => Target::NoHigher,
            (None, false) => Target::NoLower,
        };
        // A sound goal's punch is each hit's own crest (a 2 dB step): the crest over 400 ms moves with how often the
        // notes come, and saturation and clipping, which the dropped distortion guard let through, flatten a hit's. It
        // may fall to the reference's own, never under it: its spread's low edge would let a matching reference's sound
        // be clipped 4 dB flatter.
        let toward_its_own =
            |spread: Option<Spread>| spread.map_or(Target::NoLower, |spread| Target::NoLowerThan { value: round1(spread.mid) });
        let m = &heard.measures;
        let guards = [
            ("punch", "Punch (crest)", Quantity::Crest, m.crest.filter(|_| !goal.sound), Target::NoLower, 1.),
            (
                "hit crest",
                "Punch at each hit (its peak against the 20 ms around it)",
                Quantity::HitCrest,
                m.hit_crest.filter(|_| goal.sound),
                toward_its_own(sounds.and_then(|r| r.sound.hit_crest)),
                2.,
            ),
            ("pumping", "Pumping", Quantity::Pumping, m.pumping, toward(sounds.and_then(|r| r.sound.pumping), true), 1.),
            ("distortion", "Distortion at peaks", Quantity::Distortion, m.distortion.filter(|_| !goal.sound), Target::NoHigher, 1.),
        ];
        for (id, label, quantity, measured, target, step) in guards {
            // An explicit target for the same measure keeps the guard beside it, unless it asks for the guard's wrong
            // way (punch at most, pumping at least) or pins it (a value, a range): then the two couldn't both pass.
            let higher = target.limit(0.).is_some_and(|(up, _)| up);
            let conflicts = items.iter().any(|item| {
                item.quantity == quantity
                    && match item.target {
                        Target::Exactly { .. } | Target::Between { .. } => true,
                        Target::AtMost { .. } => !higher,
                        Target::AtLeast { .. } => higher,
                        _ => false,
                    }
            });
            if measured.is_some() && !conflicts {
                items.push(item(id, label, Role::Guard, "dB", quantity, target, step));
            }
        }
        // Loudness with no number asked for (a sound's, or a goal of peaks or balance), held where the first listen heard
        // it: every round is brought back there, so a change is heard at the same loudness and quieter isn't a fix.
        if let Some(value) = m.integrated.filter(|_| !items.iter().any(|item| item.quantity == Quantity::Integrated)) {
            items.push(item(
                "loudness",
                "Loudness (held where it was)",
                Role::Guard,
                "LUFS",
                Quantity::Integrated,
                Target::Kept { value: round1(value) },
                1.,
            ));
        }
        if !items.iter().any(|item| item.quantity == Quantity::Clipped) {
            // A step is a twentieth of what clips now: a few samples either way between listens isn't a change.
            let step = (heard.measures.clipped as f64 * 0.05).max(1.).round();
            items.push(item("clipping", "Clipped samples", Role::Guard, "", Quantity::Clipped, Target::AtMost { value: 0. }, step));
        }
        Self { items }
    }

    /// What each item reads from a listen (and, for masking, the focus element's own listen).
    pub fn read(&self, heard: &Heard, focus: Option<&Heard>) -> Vec<Option<f64>> {
        self.read_with(heard, focus, None)
    }

    /// As `read`, with masking read against `before_main` when it was heard: the mix before Main's chain, as the focus
    /// is, so a gain, a limiter or an EQ on Main moves neither reading.
    pub fn read_with(&self, heard: &Heard, focus: Option<&Heard>, before_main: Option<&Heard>) -> Vec<Option<f64>> {
        self.items.iter().map(|item| reading(&item.quantity, heard, focus, before_main).filter(|value| value.is_finite())).collect()
    }

    /// The items a listen can't read, taken off the checklist (and said): what can't be measured can't be judged, and an
    /// item left on that reads nothing would pass as within tolerance. Their labels. An effect the sound doesn't have
    /// yet stays: its depth reads as none (no echoes, no swing), and its time (the reference's, to aim the effect at)
    /// reads once it's there.
    pub fn drop_unreadable(&mut self, values: &mut Vec<Option<f64>>) -> Vec<String> {
        let reads = |quantity: Quantity, none: f64| {
            self.items.iter().zip(values.iter()).any(|(item, value)| item.quantity == quantity && *value == Some(none))
        };
        let (no_echo, no_swing) = (reads(Quantity::EchoFalls, effects::NO_ECHO), reads(Quantity::Swing, 0.));
        let mut dropped = vec![];
        let mut kept = vec![];
        for (item, value) in self.items.drain(..).zip(values.drain(..)) {
            let waiting = match item.quantity {
                Quantity::EchoTime => no_echo,
                Quantity::Modulation => no_swing,
                _ => false,
            };
            if value.is_none() && item.role != Role::Guard && !waiting {
                dropped.push(item.label.clone());
            } else {
                kept.push((item, value));
            }
        }
        (self.items, *values) = kept.into_iter().unzip();
        dropped
    }

    /// It without the items at `indices`, the rest in order.
    pub fn without(&self, indices: &[usize]) -> Checklist {
        Checklist {
            items: self.items.iter().enumerate().filter(|(index, _)| !indices.contains(index)).map(|(_, item)| item.clone()).collect(),
        }
    }

    /// Whether anything on it is to be worked toward (not only guards).
    pub fn has_targets(&self) -> bool {
        self.items.iter().any(|item| item.role != Role::Guard)
    }

    /// `after` as it will read once loudness is brought back by `gain` dB: peaks move with it (unless a limiter after
    /// the gain holds them, then `gain` is 0 here), and how many samples clip can't be told until it's heard, so it
    /// reads as before.
    pub fn at_level(&self, before: &[Option<f64>], after: &[Option<f64>], gain: f64) -> Vec<Option<f64>> {
        self.items
            .iter()
            .zip(before.iter().zip(after))
            .map(|(item, (before, after))| match item.quantity {
                Quantity::TruePeak => after.map(|peak| peak + gain),
                Quantity::Clipped if gain != 0. => before.or(*after),
                _ => *after,
            })
            .collect()
    }

    /// The points an EQ is fitted to toward a reference's shape: each region's centre (Hz), how far it's off (dB: an
    /// open gap pulls its way, one in tolerance is held at 0 so a wide band can't push it out) and its weight.
    pub fn region_points(&self, whole: &[Option<f64>]) -> Vec<(f64, f64, f64)> {
        self.items
            .iter()
            .zip(whole)
            .filter_map(|(item, value)| match (&item.quantity, item.target, value) {
                (Quantity::Region { region }, Target::Between { low, high }, Some(value)) => {
                    let (_, from, to) = REGIONS[*region];
                    let gap = if item.gap(Some(*value)) > 0. { (low + high) / 2. - value } else { 0. };
                    Some(((THIRDS[from] * THIRDS[to]).sqrt(), gap, 1. / item.jnd.max(0.1)))
                }
                _ => None,
            })
            .collect()
    }

    /// The biggest gap, the item to work on next; None when every item is within tolerance.
    pub fn next(&self, values: &[Option<f64>]) -> Option<usize> {
        self.next_skipping(values, &[])
    }

    /// The biggest gap, passing over `skip` (targets that changes keep failing on) while another is still off. One that
    /// can't be read now is open, never met, but no change can be judged on it: it comes once nothing readable is off.
    /// A sound's or an effect's measure that its effect hides (a decay under a long tail) isn't worked on until it reads
    /// again, and the run can end met without it.
    pub fn next_skipping(&self, values: &[Option<f64>], skip: &[usize]) -> Option<usize> {
        let mut open: Vec<(usize, f64)> = self
            .items
            .iter()
            .zip(values)
            .enumerate()
            .filter(|(_, (item, value))| item.role != Role::Guard && (value.is_some() || !item.quantity.of_sound()))
            .map(|(index, (item, value))| (index, if value.is_some() { item.gap(*value) } else { f64::INFINITY }))
            .filter(|(_, gap)| *gap > 0.)
            .collect();
        if open.iter().any(|(_, gap)| gap.is_finite()) {
            open.retain(|(_, gap)| gap.is_finite());
        }
        let fresh = open.iter().filter(|(index, _)| !skip.contains(index)).max_by(|a, b| a.1.total_cmp(&b.1));
        fresh.or_else(|| open.iter().max_by(|a, b| a.1.total_cmp(&b.1))).map(|(index, _)| *index)
    }

    /// Before against after, item by item: whether the target improved and what got audibly worse. Loudness isn't
    /// counted as worse unless it was the target: rebalancing brings it back.
    pub fn verdict(&self, target: Option<usize>, before: &[Option<f64>], after: &[Option<f64>]) -> Verdict {
        let mut rows = vec![];
        let mut hurt = vec![];
        let mut improved = false;
        let mut total = (0., 0.);
        // Bringing peaks or loudness to a target squeezes dynamics by about as much as it moves them: punch may drop
        // that far (and pumping rise half as far) before it counts against the change, no further.
        let allowance = target
            .filter(|index| {
                matches!(
                    self.items[*index].quantity,
                    Quantity::TruePeak | Quantity::Integrated | Quantity::Plr | Quantity::Psr | Quantity::Range
                )
            })
            .and_then(|index| Some((after[index]? - before[index]?).abs()))
            .unwrap_or(0.);
        let mut lost = vec![];
        // Silence reads nothing anywhere. A sound's or an effect's measure can go unread on its own while the rest of
        // the listen is heard (a reverb's tail filling the gaps a decay was read in): unreadable this round, not lost.
        let heard = self.items.iter().zip(after).any(|(item, value)| {
            value.is_some()
                && matches!(
                    item.quantity,
                    Quantity::Integrated | Quantity::TruePeak | Quantity::Plr | Quantity::Psr | Quantity::Crest | Quantity::Distortion
                )
        });
        for (index, item) in self.items.iter().enumerate() {
            let (b, a) = (before[index], after[index]);
            let (gap_before, gap_after) = (item.gap(b), item.gap(a));
            // A learned model that couldn't hear this listen (it couldn't be fetched, say) says nothing either way.
            let unheard = a.is_none() && matches!(item.quantity, Quantity::Vibe { .. } | Quantity::EffectStyle { .. });
            let unread = a.is_none() && heard && item.quantity.of_sound();
            // A reading that's gone (silence, or the part stopped playing) is never within tolerance.
            if b.is_some() && a.is_none() && !unheard && !unread {
                lost.push(index);
            }
            let is_target = target == Some(index);
            // A limiter bringing peaks down flattens them a little too.
            let peaks = target.is_some_and(|index| self.items[index].quantity == Quantity::TruePeak);
            let slack = match item.quantity {
                Quantity::Crest | Quantity::HitCrest => allowance,
                Quantity::Pumping => allowance / 2.,
                Quantity::Distortion if peaks => allowance / 2.,
                _ => 0.,
            };
            let change = match (b, a) {
                _ if unheard || unread => Change::Same,
                // Nothing to compare with: read in tolerance now, the target is met; anything else can't be told.
                (None, _) => {
                    if is_target && a.is_some() && gap_after == 0. {
                        Change::Better
                    } else {
                        Change::Same
                    }
                }
                (Some(_), None) => Change::Worse,
                (Some(b), Some(a)) => match item.target.limit(b) {
                    // A guard: worse past where it may go, better by a step the other way.
                    Some((up, limit)) => {
                        let (past, back) = if up { (a - limit, b - a) } else { (limit - a, a - b) };
                        if past > item.jnd + slack {
                            Change::Worse
                        } else if back > item.jnd + slack {
                            Change::Better
                        } else {
                            Change::Same
                        }
                    }
                    None if gap_after < gap_before - 0.5 || (gap_before > 0. && gap_after == 0.) => Change::Better,
                    // Worse by a step, or out of tolerance by half of one.
                    None if gap_after > gap_before + 1. || (gap_before == 0. && gap_after > 0.5) => Change::Worse,
                    None => Change::Same,
                },
            };
            if is_target && change == Change::Better {
                improved = true;
            }
            if !is_target && change == Change::Worse && (item.quantity != Quantity::Integrated || lost.contains(&index)) {
                hurt.push(index);
            }
            if item.role != Role::Guard && b.is_some() && !unread {
                total.0 += gap_before;
                total.1 += gap_after;
            }
            rows.push(Row {
                id: item.id.clone(),
                label: item.label.clone(),
                unit: item.unit.clone(),
                wanted: item.wanted(),
                before: b.map(round1),
                after: a.map(round1),
                gap_before: round1(gap_before),
                gap_after: round1(gap_after),
                change,
            });
        }
        // Without a named target, the change has to close the gaps as a whole.
        if target.is_none() && total.1 < total.0 - 0.5 {
            improved = true;
        }
        let kept = improved && hurt.is_empty() && lost.is_empty();
        let why = if !lost.is_empty() {
            format!(
                "{} couldn't be read after it (silence, or it stopped playing there)",
                lost.iter().map(|index| self.items[*index].label.to_lowercase()).collect::<Vec<_>>().join(", ")
            )
        } else if !improved {
            match target {
                Some(index) => format!("{} didn't improve", self.items[index].label),
                None => "the gaps didn't close".into(),
            }
        } else if !hurt.is_empty() {
            format!("it hurt {}", hurt.iter().map(|index| self.items[*index].label.to_lowercase()).collect::<Vec<_>>().join(", "))
        } else {
            match target {
                Some(index) => format!("{} improved and nothing else got audibly worse", self.items[index].label),
                None => "the gaps closed and nothing got audibly worse".into(),
            }
        };
        Verdict {
            kept,
            why,
            target: target.map(|index| self.items[index].id.clone()),
            rows,
            hurt: hurt.into_iter().map(|index| self.items[index].id.clone()).collect(),
        }
    }

    /// The gain that brings loudness back after a round's change (`target`, the item it works on), when it's audibly
    /// off: to its target on a round that works on loudness, where the first listen heard it when it's held, and
    /// otherwise to where it was before the change, so the change isn't judged on what a louder (or quieter) rebalance
    /// does to its punch.
    pub fn rebalance_round(&self, before: &[Option<f64>], after: &[Option<f64>], target: Option<usize>) -> Option<f64> {
        let index = self.items.iter().position(|item| item.quantity == Quantity::Integrated)?;
        if target == Some(index) || matches!(self.items[index].target, Target::Kept { .. }) {
            return self.rebalance(before, after);
        }
        let now = after[index]?;
        before[index].filter(|was| (now - was).abs() > 0.5).map(|was| round1(was - now))
    }

    /// The gain that brings loudness back to its target (or to where it was, without one), when it's audibly off.
    pub fn rebalance(&self, before: &[Option<f64>], after: &[Option<f64>]) -> Option<f64> {
        let index = self.items.iter().position(|item| item.quantity == Quantity::Integrated)?;
        let now = after[index]?;
        match self.items[index].target {
            Target::Exactly { value, within } => ((now - value).abs() > within).then_some(value - now),
            // Held where the first listen heard it, so rounds that each move it a little don't add up.
            Target::Kept { value } => ((now - value).abs() > 0.5).then_some(value - now),
            // No loudness asked for: keep it where it was.
            _ => before[index].filter(|was| (now - was).abs() > 0.5).map(|was| was - now),
        }
        .map(round1)
    }
}

/// Main's chain as masking reads it: the devices that change the mix in a way the focus element (heard before Main)
/// doesn't share, and the gain of the Utilities that only turn the level (the focus is heard that much louder too).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MainState {
    pub unfair: Vec<String>,
    pub gain: f64,
}

/// Why masking can't be read fairly on a run over the mix, when it can't: without Kumi Ears' tap first on Main, the mix
/// is heard after Main's chain but `focus` before it, so a device there (a limiter's gain, its limiting, an EQ) moves
/// one and not the other. Masked by 0 % read as 100 % with 8 dB on Main, and 100 % as 12 % under heavy limiting.
/// `devices` are Main's (`MainState`); `missed` is why that tap wasn't heard when Kumi Ears tried (None: no Max for
/// Live).
pub fn masking_unfair(focus: &str, devices: &[String], missed: Option<&str>) -> Option<String> {
    masking_unfair_in(&DawProfile::ABLETON, focus, devices, missed)
}

/// `masking_unfair`, in the DAW's words.
pub fn masking_unfair_in(profile: &DawProfile, focus: &str, devices: &[String], missed: Option<&str>) -> Option<String> {
    let master = profile.words.master;
    (!devices.is_empty()).then(|| {
        let instead = match (missed, profile.caps.ears) {
            (Some(why), _) => format!(" Kumi couldn't hear the mix as it comes into {master}'s chain this time ({why})"),
            (None, true) => format!(" With Max for Live, Kumi hears the mix as it comes into {master}'s chain and reads masking there"),
            (None, false) => String::new(),
        };
        format!(
            "Masking can't be read through {master}'s chain ({}): it's left off the checklist. To work on {focus} cutting through, judge it with {master}'s devices switched off, then the master's loudness and peaks on their own.{instead}",
            devices.join(", ")
        )
    })
}

fn item(id: &str, label: &str, role: Role, unit: &str, quantity: Quantity, target: Target, jnd: f64) -> Item {
    Item { id: id.into(), label: label.into(), role, unit: unit.into(), quantity, target, jnd, fix: None }
}

/// An explicit measure's id, label, unit and step.
fn describe(quantity: &Quantity) -> (String, String, &'static str, f64) {
    match quantity {
        Quantity::Integrated => ("loudness".into(), "Loudness".into(), "LUFS", 1.),
        Quantity::TruePeak => ("true peak".into(), "True peak".into(), "dBTP", 0.2),
        Quantity::Plr => ("dynamics".into(), "Dynamics (peak to loudness)".into(), "dB", 1.),
        Quantity::Psr => ("density".into(), "Density (peak to short-term loudness)".into(), "dB", 1.),
        Quantity::Range => ("range".into(), "Loudness range".into(), "LU", 1.),
        Quantity::Crest => ("crest".into(), "Punch (crest)".into(), "dB", 1.),
        Quantity::HitCrest => ("hit crest".into(), "Punch at each hit".into(), "dB", 2.),
        Quantity::Pumping => ("pumping".into(), "Pumping".into(), "dB", 1.),
        Quantity::Distortion => ("distortion".into(), "Distortion at peaks".into(), "dB", 1.),
        Quantity::LowWidth => ("low width".into(), "Stereo below 120 Hz".into(), "dB", 2.),
        Quantity::Rumble => ("rumble".into(), "Rumble under 30 Hz".into(), "dB", 2.),
        Quantity::Clipped => ("clipping".into(), "Clipped samples".into(), "", 1.),
        Quantity::Tilt => ("tilt".into(), "Brightness (tilt)".into(), "dB/oct", 0.3),
        Quantity::Attack => ("attack".into(), "Attack".into(), "ms", 2.),
        Quantity::Decay => ("decay".into(), "Decay".into(), "ms", 10.),
        Quantity::Sustain => ("sustain".into(), "Where it settles".into(), "dB", 2.),
        Quantity::Centroid => ("brightness".into(), "Brightness (centroid)".into(), "Hz", 50.),
        Quantity::Noise => ("noisiness".into(), "Noisiness".into(), "dB", 2.),
        Quantity::PitchDrop => ("pitch drop".into(), "Pitch drop".into(), "st", 0.5),
        Quantity::Modulation => ("modulation".into(), "Modulation rate".into(), "Hz", 0.25),
        Quantity::Width => ("width".into(), "Width".into(), "dB", 2.),
        Quantity::Bandwidth => ("top".into(), "Top (bandwidth, octaves over 1 kHz: 3 is 8 kHz)".into(), "oct", 1. / 3.),
        Quantity::NoiseFloor => ("noise floor".into(), "Noise floor".into(), "dB", 3.),
        Quantity::Warmth => ("warmth".into(), "Warmth (2nd and 3rd harmonics)".into(), "dB", 2.),
        Quantity::Tail => ("tail".into(), "Tail (300 ms after a hit)".into(), "dB", 3.),
        Quantity::Crackle => ("crackle".into(), "Crackle".into(), "/s", 2.),
        Quantity::DecayTime => ("decay time".into(), "Decay time (a reverb's RT60)".into(), "s", 0.1),
        Quantity::Darkening => ("tail darkening".into(), "How much its tail darkens".into(), "oct", 0.25),
        Quantity::EchoTime => ("echo time".into(), "Echo time".into(), "ms", 10.),
        Quantity::EchoFalls => ("echo fall".into(), "How far each echo falls".into(), "dB", 1.5),
        Quantity::Swing => ("swing".into(), "How far it swings (modulation depth)".into(), "dB", 1.),
        Quantity::Sweep => ("sweep".into(), "How far its brightness moves".into(), "oct", 0.25),
        Quantity::TailShare => ("tail share".into(), "Its tail's share of its energy".into(), "%", 5.),
        Quantity::Vibe { .. } => ("vibe".into(), "Style and vibe, to the style model".into(), "", 0.02),
        Quantity::EffectStyle { .. } => ("effect style".into(), "Its effects, to the effects model".into(), "", 0.02),
        Quantity::Region { region } => (format!("balance {}", REGIONS[*region].0), capital(REGIONS[*region].0), "dB", 1.),
        Quantity::Problem { problem, low, high, .. } => {
            (format!("{problem:?} {}", hertz((low * high).sqrt())).to_lowercase(), format!("{problem:?}"), "dB", 1.)
        }
    }
}

/// A quantity read from a listen: None when it can't be read there (silence reads as nothing, never as a number).
pub fn read(quantity: &Quantity, heard: &Heard, focus: Option<&Heard>) -> Option<f64> {
    reading(quantity, heard, focus, None).filter(|value| value.is_finite())
}

fn reading(quantity: &Quantity, heard: &Heard, focus: Option<&Heard>, before_main: Option<&Heard>) -> Option<f64> {
    let m: &Measures = &heard.measures;
    match quantity {
        Quantity::Integrated => m.integrated,
        Quantity::TruePeak => Some(m.true_peak),
        Quantity::Plr => m.plr,
        Quantity::Psr => m.psr,
        Quantity::Range => m.range,
        Quantity::Crest => m.crest,
        Quantity::HitCrest => m.hit_crest,
        Quantity::Pumping => m.pumping,
        Quantity::Distortion => m.distortion,
        Quantity::LowWidth => m.low_width,
        Quantity::Rumble => m.rumble,
        Quantity::Clipped => Some(m.clipped as f64),
        Quantity::Tilt => Some(m.tilt),
        Quantity::Attack => m.attack,
        Quantity::Decay => m.decay,
        Quantity::Sustain => m.sustain,
        Quantity::Centroid => m.centroid,
        Quantity::Noise => m.noise,
        Quantity::PitchDrop => m.pitch_drop,
        Quantity::Modulation => m.modulation,
        Quantity::Width => sound::width(heard),
        Quantity::Bandwidth => sound::bandwidth(heard).map(|hz| octaves(hz / 1000.)),
        Quantity::NoiseFloor => sound::noise_floor(heard),
        Quantity::Warmth => sound::harmonics(heard).map(|harmonics| harmonics.warmth),
        Quantity::Tail => sound::tail(heard),
        Quantity::Crackle => Some(m.crackle),
        Quantity::DecayTime => effects::decay_time(heard),
        Quantity::Darkening => effects::darkening(heard),
        Quantity::EchoTime => effects::echo(heard).map(|echo| echo.ms),
        Quantity::EchoFalls => effects::echo_falls(heard),
        Quantity::Swing => effects::swing(heard),
        Quantity::Sweep => effects::sweep(heard).map(|(octaves, _)| octaves),
        Quantity::TailShare => effects::tail_share(heard),
        Quantity::Vibe { to } => embed::distance(heard.embedding.as_ref()?.vibe.as_deref()?, to).map(round2),
        Quantity::EffectStyle { to } => embed::distance(heard.embedding.as_ref()?.effects.as_deref()?, to).map(round2),
        Quantity::Region { region } => Some(round1(region_level(&m.balance, *region))),
        Quantity::Problem { problem, low, high, steady, focus: name } => match problem {
            ProblemKind::Harshness | ProblemKind::Resonance => Some(region_excess(heard, *low, *high, *steady)),
            ProblemKind::LoudNote => Some(
                detect::low_end(heard)
                    .into_iter()
                    .find(|p| p.kind == ProblemKind::LoudNote && overlaps(p, *low, *high))
                    .map_or(0., |p| p.excess),
            ),
            ProblemKind::Masking => {
                let _ = name;
                detect::masking_share(focus?, before_main.unwrap_or(heard))
            }
            _ => None,
        },
    }
}

fn overlaps(problem: &Problem, low: f64, high: f64) -> bool {
    problem.hz.is_some_and(|[from, to]| from < high && to > low)
}

/// How far the short-term spectrum stands over its neighbours (a quarter to a full octave away) between `low` and `high`: the median over
/// the loud frames for a steady problem, the 90th percentile for one that comes and goes. Read whether or not it's
/// still bad enough to be found, so a fix shows as a number going down.
pub fn region_excess(heard: &Heard, low: f64, high: f64, steady: bool) -> f64 {
    region_excess_with(heard, low, high, steady, &|_| 0.)
}

/// `region_excess` as it would read with each frequency moved by `shift` dB (an EQ's curve): what a cut would do,
/// before it's heard.
pub fn region_excess_with(heard: &Heard, low: f64, high: f64, steady: bool, shift: &dyn Fn(f64) -> f64) -> f64 {
    region_excess_in(heard, low, high, steady, 0..heard.frames.fine.len(), shift)
}

/// Where in what was heard a problem between `low` and `high` stands out most: the start of the `seconds`-long
/// stretch (moved a bar at a time, `step` seconds) where it reads highest.
pub fn worst_stretch(heard: &Heard, low: f64, high: f64, steady: bool, seconds: f64, step: f64) -> Option<f64> {
    let hop = heard.frames.hop;
    let count = heard.frames.fine.len();
    let length = (seconds / hop).round() as usize;
    if hop <= 0. || length == 0 || count <= length {
        return None;
    }
    let stride = ((step / hop).round() as usize).max(1);
    // The stretches overlap about eight times over: each frame's excess is worked out once, and each stretch reads
    // its loud frames' from that.
    let bins = bins_between(low, high);
    let excess: Vec<f64> = match bins.is_empty() {
        true => vec![],
        false => heard.frames.fine.iter().map(|fine| frame_excess(fine, &bins)).collect(),
    };
    (0..=count - length)
        .step_by(stride)
        .map(|at| {
            let range = at..at + length;
            let read = |frame: usize| excess[frame];
            (at, if bins.is_empty() { 0. } else { excess_over(heard, steady, range, &read) })
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(at, _)| at as f64 * hop)
}

/// Where a bass note between `low` and `high` plays most: the start of the `seconds`-long stretch (moved `step`
/// seconds at a time) with the most of its frames, so a change to it is heard where it is.
pub fn note_stretch(heard: &Heard, low: f64, high: f64, seconds: f64, step: f64) -> Option<f64> {
    let frames = &heard.frames;
    let hop = frames.bass_hop;
    let length = (seconds / hop.max(1e-9)).round() as usize;
    if hop <= 0. || length == 0 || frames.bass.len() <= length {
        return None;
    }
    let playing: Vec<u32> =
        frames.bass.iter().map(|pitch| u32::from(pitch.is_some_and(|(hz, _)| (low..=high).contains(&(hz as f64))))).collect();
    let stride = ((step / hop).round() as usize).max(1);
    (0..=playing.len() - length)
        .step_by(stride)
        .map(|at| (at, playing[at..at + length].iter().sum::<u32>()))
        .filter(|(_, count)| *count > 0)
        .max_by_key(|(_, count)| *count)
        .map(|(at, _)| at as f64 * hop)
}

fn region_excess_in(heard: &Heard, low: f64, high: f64, steady: bool, range: std::ops::Range<usize>, shift: &dyn Fn(f64) -> f64) -> f64 {
    let bins = bins_between(low, high);
    if bins.is_empty() {
        return 0.;
    }
    let moved: Vec<f32> = (0..FINE_BINS).map(|bin| shift(fine_hz(bin)) as f32).collect();
    let read = |frame: usize| {
        let fine: Vec<f32> = heard.frames.fine[frame].iter().zip(&moved).map(|(db, by)| db + by).collect();
        frame_excess(&fine, &bins)
    };
    excess_over(heard, steady, range, &read)
}

/// The fine bins between `low` and `high` Hz (not the edge ones).
fn bins_between(low: f64, high: f64) -> Vec<usize> {
    (1..FINE_BINS - 1).filter(|bin| (low..=high).contains(&fine_hz(*bin))).collect()
}

/// How far a frame's loudest bin among `bins` stands over the level around it, dB.
fn frame_excess(fine: &[f32], bins: &[usize]) -> f64 {
    let power: Vec<f64> = fine.iter().map(|db| 10f64.powf(*db as f64 / 10.)).collect();
    bins.iter().map(|bin| fine[*bin] as f64 - detect::local_level(&power, *bin)).fold(f64::MIN, f64::max)
}

/// A stretch's excess: its loud frames' (within 20 dB of its loudest), their median when steady, else the 90th
/// percentile, each read by `excess`.
fn excess_over(heard: &Heard, steady: bool, range: std::ops::Range<usize>, excess: &dyn Fn(usize) -> f64) -> f64 {
    let frames = &heard.frames;
    let range = range.start.min(frames.fine.len())..range.end.min(frames.fine.len());
    let mut levels: Vec<f64> = frames.level[range.clone()].iter().map(|level| *level as f64).collect();
    levels.sort_by(f64::total_cmp);
    if levels.is_empty() {
        return 0.;
    }
    let loud = percentile(&levels, 0.95) - 20.;
    let mut excesses: Vec<f64> = range.filter(|frame| frames.level[*frame] as f64 >= loud).map(excess).collect();
    excesses.sort_by(f64::total_cmp);
    round1(percentile(&excesses, if steady { 0.5 } else { 0.9 }).max(0.))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Better,
    Same,
    Worse,
}

/// One checklist line, before and after a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub wanted: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub gap_before: f64,
    pub gap_after: f64,
    pub change: Change,
}

/// Keep or revert, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub kept: bool,
    pub why: String,
    pub target: Option<String>,
    pub rows: Vec<Row>,
    pub hurt: Vec<String>,
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}
pub fn number(value: f64) -> String {
    let rounded = (value * 10.).round() / 10.;
    if rounded == rounded.trunc() {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.1}")
    }
}
fn round2(value: f64) -> f64 {
    (value * 100.).round() / 100.
}

pub fn round1(value: f64) -> f64 {
    (value * 10.).round() / 10.
}

/// kHz as octaves over 1 kHz (where a sound's top is judged: it moves in third-octaves).
fn octaves(khz: f64) -> f64 {
    round2(khz.max(0.02).log2())
}

/// The smallest bell cut that brings a peak between `low` and `high` to `wanted` dB over its neighbours, predicted on
/// what was heard: every width from `q` out, every depth to 12 dB, the one that changes least of the rest of the
/// spectrum. With none enough, the deepest the limits allow. The band and the excess it predicts.
pub fn plan_cut(heard: &Heard, low: f64, high: f64, steady: bool, wanted: f64, q: f64, rate: f64) -> (Band, f64) {
    let center = (low * high).sqrt();
    let widths = [q, 0.7, 1., 1.4, 2., 2.8, 4., 5.6, 8.];
    let mut best: Option<(f64, Band, f64)> = None;
    let mut deepest: Option<(Band, f64)> = None;
    for &q in widths.iter().filter(|q| **q > 0.) {
        for step in 1..=24 {
            let band = Band { shape: Shape::Bell, hz: center, db: -0.5 * step as f64, q };
            let predicted = region_excess_with(heard, low, high, steady, &|hz| response(&band, hz, rate));
            if deepest.as_ref().is_none_or(|(_, excess)| predicted < *excess) {
                deepest = Some((band, predicted));
            }
            if predicted <= wanted {
                // What else it moves: the mean change over the fine bins, outside the peak's own band.
                let collateral =
                    (0..FINE_BINS).map(fine_hz).filter(|hz| *hz < low || *hz > high).map(|hz| response(&band, hz, rate).abs()).sum::<f64>()
                        / FINE_BINS as f64;
                let cost = collateral + band.db.abs() * 0.05;
                if best.as_ref().is_none_or(|(known, _, _)| cost < *known) {
                    best = Some((cost, band, predicted));
                }
                break;
            }
        }
    }
    match best {
        Some((_, band, predicted)) => (band, predicted),
        None => deepest.unwrap_or((Band { shape: Shape::Bell, hz: center, db: 0., q }, region_excess(heard, low, high, steady))),
    }
}

#[cfg(test)]
mod word_tests {
    use super::*;

    #[test]
    fn predicted_masking_stays_a_percentage_even_when_the_excerpt_moves_further() {
        let problem = |problem| Quantity::Problem { problem, low: 40., high: 120., steady: true, focus: None };
        let masking = problem(ProblemKind::Masking);
        assert_eq!(masking.moved(89., 85., 99.), 100.);
        assert_eq!(masking.moved(89., 85., 80.), 84.);
        assert_eq!(masking.moved(5., 85., 60.), 0.);
        assert_eq!(problem(ProblemKind::Harshness).moved(95., 4., 12.), 103.);
    }

    #[test]
    fn the_fixes_name_the_dawss_devices_and_lives_stay_as_they_were() {
        let fixes = [
            "an EQ Eight toward the reference's shape (tune with how: fit)",
            "mono below about 120 Hz (Utility's Bass Mono) (tune with how: fit calculates the cut)",
            "a high pass at about 25–30 Hz",
        ];
        let checklist = || Checklist {
            items: fixes
                .iter()
                .map(|fix| Item {
                    fix: Some((*fix).into()),
                    ..item("x", "X", Role::Guard, "dB", Quantity::Integrated, Target::AtMost { value: 0. }, 1.)
                })
                .collect(),
        };
        let mut live = checklist();
        live.in_words(&DawProfile::ABLETON);
        assert_eq!(live.items.iter().map(|item| item.fix.as_deref().unwrap()).collect::<Vec<_>>(), fixes);
        let mut other = checklist();
        other.in_words(&DawProfile::UNKNOWN);
        assert_eq!(
            other.items.iter().map(|item| item.fix.as_deref().unwrap()).collect::<Vec<_>>(),
            [
                "an EQ toward the reference's shape (tune with how: fit)",
                "mono below about 120 Hz (tune with how: fit calculates the cut)",
                "a high pass at about 25–30 Hz"
            ]
        );
    }
}
