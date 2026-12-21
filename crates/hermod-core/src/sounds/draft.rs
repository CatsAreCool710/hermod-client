//! Desktop preview state. Only Apply writes files or changes the mixer.
use super::*;

#[derive(Default)]
struct Edits {
    create: bool,
    files: HashMap<Tone, Option<PathBuf>>,
    pack: SoundPack,
}

fn path(name: &str) -> anyhow::Result<PathBuf> {
    check_name(name)?;
    Ok(sounds_dir()
        .ok_or_else(|| anyhow!("no data folder for sound packs"))?
        .join(name))
}

pub struct Draft {
    original: crate::audio_settings::AudioSettings,
    original_name: Option<String>,
    packs: HashMap<String, Edits>,
    name: Option<String>,
    pub style: SoundStyle,
    pub volume: u16,
    enabled: HashMap<Tone, bool>,
}

impl Default for Draft {
    fn default() -> Self {
        let original = crate::audio_settings::get();
        let mut packs = HashMap::new();
        let name = PACK.read().as_ref().map(|p| {
            packs.insert(
                p.name.clone(),
                Edits {
                    pack: (**p).clone(),
                    ..Default::default()
                },
            );
            p.name.clone()
        });
        Self {
            original_name: name.clone(),
            name,
            packs,
            volume: original.sounds_volume,
            style: SoundStyle::named(&original.sound_style).unwrap_or_default(),
            original,
            enabled: HashMap::new(),
        }
    }
}

impl Draft {
    pub fn selected(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn create(&mut self, name: String) -> anyhow::Result<()> {
        if self.packs.contains_key(&name) || path(&name)?.exists() {
            bail!("there is a sound pack called that already");
        }
        self.packs.insert(
            name.clone(),
            Edits {
                create: true,
                ..Default::default()
            },
        );
        self.name = Some(name);
        Ok(())
    }

    pub fn select(&mut self, name: Option<String>) -> anyhow::Result<Vec<String>> {
        let mut warnings = vec![];
        if let Some(n) = &name
            && !self.packs.contains_key(n)
        {
            let (pack, problems) = SoundPack::load(&path(n)?)?;
            warnings = problems;
            self.packs.insert(
                n.clone(),
                Edits {
                    pack,
                    ..Default::default()
                },
            );
        }
        self.name = name;
        // Visiting several large packs should only keep the one being
        // previewed and those that actually have edits.
        self.packs.retain(|n, edits| {
            self.name.as_ref() == Some(n) || edits.create || !edits.files.is_empty()
        });
        Ok(warnings)
    }

    pub fn set_on(&mut self, tone: Tone, on: bool) {
        self.enabled.insert(tone, on);
    }

    pub fn change(&mut self, tone: Tone, file: Option<PathBuf>) -> anyhow::Result<()> {
        let edits = self
            .name
            .as_ref()
            .and_then(|n| self.packs.get_mut(n))
            .ok_or_else(|| anyhow!("choose a pack first"))?;
        if let Some(f) = &file {
            extension(f)?;
            edits.pack.clips.insert(tone, Arc::new(decode(f)?));
        } else {
            edits.pack.clips.remove(&tone);
        }
        edits.files.insert(tone, file);
        Ok(())
    }

    pub fn rows(&self) -> Vec<SoundRow> {
        let pack = self.name.as_ref().and_then(|n| self.packs.get(n));
        Tone::ALL
            .iter()
            .map(|&tone| SoundRow {
                tone,
                on: self
                    .enabled
                    .get(&tone)
                    .copied()
                    .unwrap_or_else(|| self.original.sound_on(tone)),
                own: pack.is_some_and(|p| {
                    p.pack.clips.contains_key(&tone) || (p.create && !p.files.contains_key(&tone))
                }),
            })
            .collect()
    }

    pub fn preview(&self, tones: Vec<Tone>) {
        let clips = self
            .name
            .as_ref()
            .and_then(|n| self.packs.get(n))
            .map(|e| e.pack.clips.clone())
            .unwrap_or_default();
        let style = self.style;
        crate::audio::preview_with(
            tones,
            f32::from(self.volume.min(100)) / 100.0,
            move |tone, rate| {
                if let Some(clip) = clips.get(&tone) {
                    crate::audio::resample_all(clip.rate, rate, &clip.samples)
                } else {
                    crate::sound_styles::samples_in(style, tone, rate)
                }
            },
        );
    }

    fn merge(&self, settings: &mut crate::audio_settings::AudioSettings) {
        if self.volume != self.original.sounds_volume {
            settings.sounds_volume = self.volume;
        }
        if self.style != SoundStyle::named(&self.original.sound_style).unwrap_or_default() {
            settings.sound_style = if self.style == SoundStyle::default() {
                String::new()
            } else {
                self.style.name().to_string()
            };
        }
        for (&tone, &on) in &self.enabled {
            if on == self.original.sound_on(tone) {
                continue;
            }
            if on {
                settings.sounds_off.remove(tone.name());
            } else {
                settings.sounds_off.insert(tone.name().into());
            }
        }
    }

    pub fn apply(&mut self) -> anyhow::Result<()> {
        let mut reload = self.name != self.original_name;
        for (name, edits) in &mut self.packs {
            if !edits.create && edits.files.is_empty() {
                continue;
            }
            let dir = path(name)?;
            if edits.create {
                write_style(&dir, self.style)?;
                edits.create = false;
            }
            for (&tone, file) in &edits.files {
                let keep = if let Some(f) = file {
                    let to = dir.join(format!("{}.{}", tone.name(), extension(f)?));
                    decode(f)?;
                    if to.canonicalize().ok().as_ref() != Some(&f.canonicalize()?) {
                        let mut out = tempfile::NamedTempFile::new_in(&dir)?;
                        std::io::copy(&mut File::open(f)?, &mut out)?;
                        out.persist(&to)?;
                    }
                    Some(to)
                } else {
                    None
                };
                for old in files_for(&dir, tone) {
                    if Some(&old) != keep.as_ref()
                        && !keep
                            .as_ref()
                            .is_some_and(|k| k.canonicalize().ok() == old.canonicalize().ok())
                    {
                        std::fs::remove_file(old)?;
                    }
                }
            }
            reload |= self.name.as_ref() == Some(name) || self.original_name.as_ref() == Some(name);
            edits.files.clear();
        }
        if reload {
            choose(self.name.as_deref())?;
        }
        crate::audio_settings::save_sounds(|s| self.merge(s))?;
        *self = Self::default();
        Ok(())
    }
}

fn extension(file: &Path) -> anyhow::Result<String> {
    file.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| EXTENSIONS.contains(&e.as_str()))
        .ok_or_else(|| anyhow!("choose a WAV, OGG, FLAC or MP3 file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_preview_discards_file_edits_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("granted.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&file, spec).unwrap();
        for _ in 0..4800 {
            writer.write_sample(500i16).unwrap();
        }
        writer.finalize().unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let mut draft = Draft::default();
        let (pack, problems) = SoundPack::load(dir.path()).unwrap();
        assert!(problems.is_empty());
        draft.name = Some(pack.name.clone());
        draft.packs.insert(
            pack.name.clone(),
            Edits {
                pack,
                ..Default::default()
            },
        );
        draft.change(Tone::Granted, None).unwrap();
        draft.change(Tone::Busy, Some(file.clone())).unwrap();
        let rows = draft.rows();
        assert!(!rows.iter().find(|r| r.tone == Tone::Granted).unwrap().own);
        assert!(rows.iter().find(|r| r.tone == Tone::Busy).unwrap().own);
        drop(draft);
        assert_eq!(std::fs::read(file).unwrap(), bytes);
        assert!(!dir.path().join("busy.wav").exists());
    }

    #[test]
    fn dropping_a_preview_never_changes_the_mixer_or_pack() {
        let before = crate::audio_settings::get();
        let name = current();
        let mut preview = Draft::default();
        preview.volume = if before.sounds_volume == 0 { 90 } else { 0 };
        preview.style = *SoundStyle::ALL
            .iter()
            .find(|s| **s != preview.style)
            .unwrap();
        preview.select(None).unwrap();
        let on = before.sound_on(Tone::Granted);
        preview.set_on(Tone::Granted, !on);
        assert_ne!(
            preview
                .rows()
                .iter()
                .find(|r| r.tone == Tone::Granted)
                .unwrap()
                .on,
            on
        );
        let mut changed = before.clone();
        changed.output_volume = 17;
        preview.merge(&mut changed);
        assert_eq!(changed.output_volume, 17);
        assert_eq!(changed.sounds_volume, preview.volume);
        assert_ne!(changed.sound_on(Tone::Granted), on);
        drop(preview);
        assert_eq!(current(), name);
        assert_eq!(crate::audio_settings::get(), before);
    }
}
