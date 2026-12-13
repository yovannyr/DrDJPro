//! Explicit relative control or edition selection based on valid xwax positions.
use crate::{relative::Relative, Decoder, Error, Observation, Record};

const RECORDS: [Record; 7] = [
    Record::SeratoSecondEditionA,
    Record::SeratoSecondEditionB,
    Record::SeratoCd,
    Record::TraktorA,
    Record::TraktorB,
    Record::RekordboxA,
    Record::RekordboxB,
];

const LOCK_MS: u32 = 40;
const LOCK_STREAK: usize = 3;

#[derive(Clone, Copy)]
pub(crate) enum Selection {
    Profiles(Option<Record>),
    LearnRelative,
}

pub(crate) struct Selector {
    decoders: Vec<(Record, Decoder)>,
    relative: Option<Relative>,
    locked: Option<usize>,
    ambiguous: bool,
    candidate: Option<usize>,
    streak: usize,
    frames: usize,
    lock_frames: usize,
}

impl Selector {
    pub(crate) fn new(selection: Selection, rate: u32, phono: bool) -> Result<Self, Error> {
        let (editions, relative) = match &selection {
            Selection::Profiles(Some(edition)) => (std::slice::from_ref(edition), None),
            Selection::Profiles(None) => (&RECORDS[..], None),
            Selection::LearnRelative => (&[][..], Some(Relative::new(rate))),
        };
        let mut decoders = Vec::with_capacity(editions.len());
        for &edition in editions {
            decoders.push((edition, Decoder::new(edition, rate, phono)?));
        }
        Ok(Self {
            decoders,
            relative,
            locked: (editions.len() == 1).then_some(0),
            ambiguous: false,
            candidate: None,
            streak: 0,
            frames: 0,
            lock_frames: (rate * LOCK_MS).div_ceil(1000) as usize,
        })
    }

    pub(crate) fn submit(&mut self, pcm: &[i16]) -> Result<Option<Observation>, Error> {
        if let Some(relative) = &mut self.relative {
            return Ok(relative.submit(pcm));
        }
        if let Some(index) = self.locked {
            return self.decoders[index].1.submit(pcm);
        }
        if self.ambiguous {
            return Ok(None);
        }
        let mut valid = None;
        for (index, (_, decoder)) in self.decoders.iter_mut().enumerate() {
            if let Some(observation) = decoder.submit(pcm)? {
                if valid.is_some() {
                    // Two valid positions in one block require an explicit choice.
                    self.ambiguous = true;
                    return Ok(None);
                }
                valid = Some((index, observation));
            }
        }
        let candidate = valid.map(|(index, _)| index);
        if self.candidate != candidate {
            self.candidate = candidate;
            self.streak = 0;
            self.frames = 0;
        }
        if let Some((index, observation)) = valid {
            self.streak += 1;
            self.frames += pcm.len() / 2;
            if self.streak >= LOCK_STREAK && self.frames >= self.lock_frames {
                self.locked = Some(index);
                return Ok(Some(observation));
            }
        }
        Ok(None)
    }

    pub(crate) fn reset(&mut self) {
        if let Some(relative) = &mut self.relative {
            relative.reset();
            return;
        }
        for (_, decoder) in &mut self.decoders {
            decoder.reset();
        }
        self.candidate = None;
        self.streak = 0;
        self.frames = 0;
        // A discontinuity must neither switch editions nor clear ambiguity.
    }

    pub(crate) fn record(&self) -> Option<Record> {
        self.locked.map(|index| self.decoders[index].0)
    }

    pub(crate) fn ambiguous(&self) -> bool {
        self.ambiguous
    }

    pub(crate) fn relative_ready(&self) -> bool {
        self.relative.as_ref().is_some_and(Relative::ready)
    }
}
