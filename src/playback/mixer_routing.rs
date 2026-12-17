//! Channel-strip decisions run on the control thread. PFL keeps its own pre-fader route.
use super::{DualDeckEngine, MixerLevels};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Assignment {
    Left,
    Center,
    Right,
}

impl Assignment {
    pub(crate) fn from_index(index: i32) -> Self {
        match index {
            0 => Self::Left,
            2 => Self::Right,
            _ => Self::Center,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Strip {
    pub assignment: Assignment,
    pub muted: bool,
    pub solo: bool,
}

impl Strip {
    pub(crate) const fn new(assignment: Assignment) -> Self {
        Self {
            assignment,
            muted: false,
            solo: false,
        }
    }
}

pub(super) const DEFAULT_STRIPS: [Strip; 2] =
    [Strip::new(Assignment::Left), Strip::new(Assignment::Right)];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Curve {
    #[default]
    Linear,
    EqualPower,
    Smooth,
}

/// A permutation per layout. Mixer controls are materialized in deck order so audio
/// renderers, meters and deck-specific automation never have to consult a routing table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Routing {
    two: [u8; 2],
    four: [u8; 4],
    pub curve: Curve,
    pub bypass: bool,
}

impl Default for Routing {
    fn default() -> Self {
        Self {
            two: [0, 1],
            four: [0, 1, 2, 3],
            curve: Curve::Linear,
            bypass: false,
        }
    }
}

impl Routing {
    fn valid(self) -> bool {
        let mut two = self.two;
        let mut four = self.four;
        two.sort_unstable();
        four.sort_unstable();
        two == [0, 1] && four == [0, 1, 2, 3]
    }

    pub(crate) fn order(self, four: bool) -> [u8; 4] {
        if four {
            self.four
        } else {
            [self.two[0], self.two[1], 2, 3]
        }
    }

    pub(crate) fn assign(&mut self, four: bool, deck: usize, channel: usize) -> bool {
        let order: &mut [u8] = if four { &mut self.four } else { &mut self.two };
        let Some(other) = order.iter().position(|&n| usize::from(n) == channel) else {
            return false;
        };
        if deck >= order.len() || deck == other {
            return false;
        }
        order.swap(deck, other);
        true
    }

    fn weights(self, position: f32) -> [f32; 2] {
        if self.bypass {
            return [1., 1.];
        }
        let x = unit(position);
        match self.curve {
            Curve::Linear => [1. - x, x],
            Curve::EqualPower => {
                let angle = x * std::f32::consts::FRAC_PI_2;
                [angle.cos().max(0.), angle.sin()]
            }
            Curve::Smooth => {
                let t = x * x * (3. - 2. * x);
                [1. - t, t]
            }
        }
    }
}

fn unit(level: f32) -> f32 {
    if level.is_finite() {
        level.clamp(0., 1.)
    } else {
        0.
    }
}

#[cfg(test)]
pub(super) fn gains(levels: MixerLevels, strips: [Strip; 2]) -> [f32; 2] {
    pair_gains(
        levels,
        strips,
        Routing::default().weights(levels.crossfader),
    )
}

fn pair_gains(levels: MixerLevels, strips: [Strip; 2], weights: [f32; 2]) -> [f32; 2] {
    let solo = strips.iter().any(|strip| strip.solo);
    let faders = [levels.channel_a, levels.channel_b];
    std::array::from_fn(|i| {
        let strip = strips[i];
        if strip.muted || (solo && !strip.solo) {
            return 0.;
        }
        let route = match strip.assignment {
            Assignment::Left => weights[0],
            Assignment::Center => 1.,
            Assignment::Right => weights[1],
        };
        unit(faders[i]) * route
    })
}

impl DualDeckEngine {
    pub(crate) fn mixer_session(&self) -> Session {
        Session {
            routing: self.routing.get(),
            four_decks: self.extra.mode.get(),
            extra: self.extra.settings.get(),
            levels: self.levels.get(),
            strips: self.strips.get(),
            master: self.master_volume(),
            mastering: self.mastering.settings(),
            mastering_presets: self.mastering_presets.get(),
            mastering_extras: self.mastering.extras(),
            mastering_venue: self.mastering_venue.get(),
            mastering_info: self.mastering_info.get(),
            eq: [super::DeckId::A, super::DeckId::B].map(|id| {
                let eq = self.eq_settings(id);
                [eq.trim, eq.low, eq.mid, eq.high, eq.filter]
            }),
        }
    }

    /// Effective per-channel gain after fader, mute, solo and crossfader routing.
    pub(crate) fn routed_gains(&self) -> [f32; 4] {
        self.routed_gains_at(self.levels.get().crossfader)
    }

    pub(super) fn routed_gains_at(&self, crossfader: f32) -> [f32; 4] {
        let levels = self.levels.get();
        let mut strips = self.strips.get();
        let extra = self.extra.settings.get();
        let mut cd = extra.map(|c| c.strip);
        let active = self.extra.mode.get();
        let cd_solo = active && cd.iter().any(|s| s.solo);
        let ab_solo = strips.iter().any(|s| s.solo);
        if cd_solo {
            for s in &mut strips {
                s.muted |= !s.solo;
            }
        }
        for s in &mut cd {
            s.muted |= !active || (ab_solo && !s.solo);
        }
        let weights = self.routing.get().weights(crossfader);
        let [a, b] = pair_gains(levels, strips, weights);
        let [c, d] = pair_gains(
            MixerLevels {
                crossfader: levels.crossfader,
                channel_a: extra[0].volume,
                channel_b: extra[1].volume,
            },
            cd,
            weights,
        );
        [a, b, c, d]
    }
    pub(crate) fn extra_routed(&self, i: usize) -> bool {
        self.master_volume() > 0. && self.routed_gains().get(i + 2).is_some_and(|g| *g > 0.)
    }
    pub(crate) fn channel_routed(&self, id: super::DeckId) -> bool {
        self.master_volume() > 0. && self.routed_gains()[id.index()] > 0.
    }
    pub(crate) fn master_volume(&self) -> f32 {
        f32::from_bits(self.master_level.load(std::sync::atomic::Ordering::Relaxed))
    }
    pub(crate) fn set_master_volume(&self, value: f32) {
        self.master_level
            .store(unit(value).to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
    pub(crate) fn set_mixer_strips(&self, levels: MixerLevels, strips: [Strip; 2]) {
        let smooth = self.strips.replace(strips) == strips;
        self.levels.set(levels);
        self.publish_mixer_gains(smooth);
    }

    pub(crate) fn mixer_routing(&self) -> (Routing, bool) {
        (self.routing.get(), self.extra.mode.get())
    }

    pub(crate) fn set_crossfade(&self, curve: Curve, bypass: bool) {
        self.routing.set(Routing {
            curve,
            bypass,
            ..self.routing.get()
        });
        self.publish_mixer_gains(true);
    }

    /// Apply a complete strip snapshot on the control thread. PFL, transports and
    /// sample positions belong to the source decks and stay with them.
    pub(crate) fn install_channels(&self, state: &Session) {
        self.routing.set(state.routing);
        self.strips.set(state.strips);
        self.levels.set(state.levels);
        for (i, id) in [super::DeckId::A, super::DeckId::B].into_iter().enumerate() {
            let _ = self.set_eq(id, Session::eq_settings(state.eq[i]));
        }
        self.set_extra_settings(state.extra);
        self.set_extra_mode(state.four_decks);
        self.publish_mixer_gains(false);
    }
}

/// Bounded UTF-8 keeps the mixer snapshot copyable. JSON stores ordinary strings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PresetText<const N: usize>([u8; N]);

impl<const N: usize> Default for PresetText<N> {
    fn default() -> Self {
        Self([0; N])
    }
}

impl<const N: usize> PresetText<N> {
    pub(crate) fn new(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.len() > N || text.chars().any(char::is_control) {
            return Err("Invalid mastering preset text.".into());
        }
        let mut bytes = [0; N];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        Ok(Self(bytes))
    }

    pub(crate) fn as_str(&self) -> &str {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(N);
        std::str::from_utf8(&self.0[..end]).unwrap_or_default()
    }
}

impl<const N: usize> serde::Serialize for PresetText<N> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de, const N: usize> serde::Deserialize<'de> for PresetText<N> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::new(&text).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct PresetInfo {
    pub name: PresetText<64>,
    pub description: PresetText<160>,
    pub venue: u8,
    pub extras: super::master_dynamics::Extras,
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Session {
    #[serde(default)]
    pub routing: Routing,
    #[serde(default)]
    pub four_decks: bool,
    pub levels: MixerLevels,
    pub strips: [Strip; 2],
    pub master: f32,
    #[serde(default = "super::master_dynamics::defaults")]
    pub mastering: [f32; 32],
    #[serde(default)]
    pub mastering_presets: [Option<[f32; 32]>; 4],
    #[serde(default)]
    pub mastering_extras: super::master_dynamics::Extras,
    #[serde(default)]
    pub mastering_venue: u8,
    #[serde(default)]
    pub mastering_info: [PresetInfo; 4],
    pub eq: [[f64; 5]; 2],
    #[serde(default)]
    pub extra: [super::extra_decks::Channel; 2],
}
impl Session {
    /// Resolve each destination channel to its old source before updating any deck.
    pub(crate) fn reroute(&mut self, routing: Routing, four: bool) {
        use super::extra_decks::Channel;
        let old = self.routing.order(self.four_decks);
        let new = routing.order(four);
        let channels = [
            Channel {
                strip: self.strips[0],
                volume: self.levels.channel_a,
                eq: self.eq[0],
            },
            Channel {
                strip: self.strips[1],
                volume: self.levels.channel_b,
                eq: self.eq[1],
            },
            self.extra[0],
            self.extra[1],
        ];
        let mut source = [0; 4];
        for (i, ch) in old.into_iter().enumerate() {
            source[usize::from(ch)] = i;
        }
        let [a, b, c, d] = new.map(|ch| channels[source[usize::from(ch)]]);
        self.levels.channel_a = a.volume;
        self.levels.channel_b = b.volume;
        self.eq = [a.eq, b.eq];
        self.strips = [a.strip, b.strip];
        self.extra = [c, d];
        self.routing = routing;
        self.four_decks = four;
    }

    pub(crate) fn eq_settings(values: [f64; 5]) -> crate::mixer_dsp::EqSettings {
        let [trim, low, mid, high, filter] = values;
        crate::mixer_dsp::EqSettings {
            trim,
            low,
            mid,
            high,
            filter,
        }
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        if [
            self.master,
            self.levels.channel_a,
            self.levels.channel_b,
            self.levels.crossfader,
        ]
        .iter()
        .all(|v| (0.0..=1.0).contains(v))
            && self.routing.valid()
            && self.extra.iter().all(|channel| channel.valid())
            && super::master_dynamics::valid(&self.mastering)
            && self.mastering_extras.valid()
            && self.mastering_venue <= 6
            && self
                .mastering_info
                .iter()
                .all(|p| p.venue <= 6 && p.extras.valid())
            && self
                .mastering_presets
                .iter()
                .flatten()
                .all(super::master_dynamics::valid)
            && self
                .eq
                .into_iter()
                .all(|bands| Self::eq_settings(bands).valid())
        {
            Ok(())
        } else {
            Err("Invalid mixer session".into())
        }
    }
}
