use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Subpixel,
    X4Plus,
    Anime,
}

pub struct Specification {
    pub id: &'static str,
    pub name: &'static str,
    pub filename: &'static str,
    pub source: &'static str,
    pub license: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: usize,
    pub native: u8,
}

impl Variant {
    pub const ALL: [Self; 3] = [Self::Subpixel, Self::X4Plus, Self::Anime];
    pub fn selected(id: &str) -> Option<Self> {
        if id.is_empty() {
            return Some(Self::Subpixel);
        }
        Self::ALL.into_iter().find(|v| v.spec().id == id)
    }
    pub fn spec(self) -> Specification {
        match self {
            Self::Subpixel => Specification {
                id: "subpixel",
                name: "Sub-pixel CNN",
                filename: "super-resolution-10.onnx",
                source: "https://github.com/onnx/models/tree/c5cae0f1942c8d7727372c7b1f6b485aa39e4421/validated/vision/super_resolution/sub_pixel_cnn_2016",
                license: "ONNX Model Zoo · Apache-2.0",
                url: "https://media.githubusercontent.com/media/onnx/models/c5cae0f1942c8d7727372c7b1f6b485aa39e4421/validated/vision/super_resolution/sub_pixel_cnn_2016/model/super-resolution-10.onnx",
                sha256: "85f36ff88cc504a24af5e0602148bc56a8aa09a58eca8c0da2756f3e8186035e",
                bytes: 240_078,
                native: 3,
            },
            Self::X4Plus => Specification {
                id: "x4plus",
                name: "Real-ESRGAN x4plus",
                filename: "RealESRGAN_x4plus.onnx",
                source: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus/tree/107475e49b7d46412cc966481efccc3500955801",
                license: "© 2021 Xintao Wang · BSD-3-Clause · SkillSafe ONNX conversion",
                url: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus/resolve/107475e49b7d46412cc966481efccc3500955801/model.onnx?download=true",
                sha256: "4851ec156207d271f5328605d0582eeb851e656227da8aca093ced9e60789291",
                bytes: 67_051_650,
                native: 4,
            },
            Self::Anime => Specification {
                id: "anime",
                name: "x4plus Anime 6B",
                filename: "RealESRGAN_x4plus_anime_6B.onnx",
                source: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b/tree/c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96",
                license: "© 2021 Xintao Wang · BSD-3-Clause · SkillSafe ONNX conversion",
                url: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b/resolve/c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96/model.onnx?download=true",
                sha256: "9a029dae374b2cd4c3eb2dbbed857e22e6d785687c767aa12828e7356b9fb378",
                bytes: 17_939_975,
                native: 4,
            },
        }
    }
    pub fn scale(self, requested: u8) -> u8 {
        let native = self.spec().native;
        if (2..=native).contains(&requested) {
            requested
        } else {
            native
        }
    }
    pub fn size(self, width: u32, height: u32, requested: u8) -> Option<(u32, u32)> {
        let factor = u32::from(self.scale(requested));
        let w = width.checked_mul(factor)?;
        let h = height.checked_mul(factor)?;
        (w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= 24_000_000).then_some((w, h))
    }
    pub fn check_folder(folder: &Path) -> Result<()> {
        local(folder)?;
        ensure!(folder.is_dir(), "Choose an existing directory");
        Ok(())
    }
    pub fn in_directory(self, folder: &Path) -> Result<Model> {
        self.open(&folder.join(self.spec().filename))
    }
    pub fn open(self, path: &Path) -> Result<Model> {
        local(path)?;
        let file = File::open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() == self.spec().bytes as u64,
            "Wrong model size"
        );
        self.read(file, |_| true)
    }
    fn read(self, mut input: impl Read, mut progress: impl FnMut(usize) -> bool) -> Result<Model> {
        let spec = self.spec();
        let mut data = Vec::with_capacity(spec.bytes);
        let mut block = [0u8; 65536];
        loop {
            ensure!(progress(data.len()), "Canceled");
            let n = input.read(&mut block)?;
            if n == 0 {
                break;
            }
            ensure!(data.len() + n <= spec.bytes, "Model exceeds expected size");
            data.extend_from_slice(&block[..n]);
        }
        ensure!(data.len() == spec.bytes, "Incomplete model");
        let digest: [u8; 32] = Sha256::digest(&data).into();
        ensure!(
            digest
                .into_iter()
                .enumerate()
                .all(|(i, b)| u8::from_str_radix(&spec.sha256[i * 2..i * 2 + 2], 16) == Ok(b)),
            "Unknown model checksum"
        );
        Ok(Model {
            variant: self,
            data,
        })
    }
    pub fn install(
        self,
        folder: &Path,
        input: impl Read,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Result<Model> {
        use std::io::Write;
        Self::check_folder(folder)?;
        let path = folder.join(self.spec().filename);
        if path.try_exists()? {
            return self.open(&path);
        }
        let model = self.read(input, &mut progress)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(&model.data)?;
        file.as_file().sync_all()?;
        ensure!(progress(model.data.len()), "Canceled");
        file.persist_noclobber(path)?;
        Ok(model)
    }
}

fn local(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "Choose a local absolute path");
    #[cfg(windows)]
    {
        use std::{
            os::windows::fs::MetadataExt,
            path::{Component, Prefix},
        };
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            anyhow::bail!("Choose a drive");
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            anyhow::bail!("Choose a local drive");
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let root = [u16::from(letter), 58, 92, 0];
        ensure!(
            matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6),
            "Choose a local drive"
        );
        for item in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            ensure!(
                item.symlink_metadata()?.file_attributes() & 0x400 == 0,
                "Choose a local path without reparse points"
            );
        }
    }
    ensure!(
        !path.symlink_metadata()?.is_symlink(),
        "Choose a regular file or directory"
    );
    Ok(())
}

pub const SHARPENS: bool = cfg!(windows);

pub fn graphics_chip() -> bool {
    #[cfg(windows)]
    {
        static FOUND: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(inference::graphics_chip);
        *FOUND
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn auto_enhance(options: &koma_domain::ReaderOptions, offline: bool) -> bool {
    let enabled = if offline {
        options.enhance_offline
    } else {
        options.enhance_online
    };
    enabled && Variant::selected(&options.model_variant).is_some()
}

pub struct Model {
    variant: Variant,
    data: Vec<u8>,
}
impl Model {
    pub fn open(path: &Path) -> Result<Self> {
        Variant::Subpixel.open(path)
    }
    pub fn variant(&self) -> Variant {
        self.variant
    }
    pub fn upscale(
        &self,
        image: &[u8],
        direct_x: bool,
        scale: u8,
        job: &Job,
        progress: impl FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        ensure!(!job.canceled(), "Canceled");
        #[cfg(windows)]
        {
            inference::upscale(
                self,
                image,
                direct_x,
                self.variant.scale(scale),
                job,
                progress,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (image, direct_x, scale, progress);
            anyhow::bail!("Windows ML is required")
        }
    }
}

pub fn enhanced_size(width: u32, height: u32) -> Option<(u32, u32)> {
    Variant::Subpixel.size(width, height, 3)
}

#[derive(Clone)]
pub struct Job {
    source: u64,
    stop: Arc<AtomicBool>,
}

impl Job {
    pub fn canceled(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

pub struct Enhancement<T> {
    running: Option<Job>,
    ready: Option<(u64, T)>,
}
impl<T> Default for Enhancement<T> {
    fn default() -> Self {
        Self {
            running: None,
            ready: None,
        }
    }
}
impl<T> Drop for Enhancement<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl<T> Enhancement<T> {
    pub fn start(&mut self, source: u64) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        let job = Job {
            source,
            stop: Arc::new(AtomicBool::new(false)),
        };
        self.running = Some(job.clone());
        Some(job)
    }
    pub fn active(&self) -> Option<&Job> {
        self.running.as_ref()
    }
    pub fn cancel(&self) {
        if let Some(job) = self.active() {
            job.stop.store(true, Ordering::Release);
        }
    }
    pub fn finish(&mut self, job: &Job, output: Option<T>) -> Option<T> {
        if !Arc::ptr_eq(&self.active()?.stop, &job.stop) {
            return None;
        }
        self.running = None;
        if job.canceled() {
            return None;
        }
        self.ready
            .replace((job.source, output?))
            .map(|(_, image)| image)
    }
    pub fn processed(&self, source: u64) -> Option<&T> {
        self.ready
            .as_ref()
            .filter(|(key, _)| *key == source)
            .map(|(_, image)| image)
    }
    pub fn has_image(&self) -> bool {
        self.ready.is_some()
    }
    pub fn remove(&mut self) -> Option<T> {
        self.cancel();
        self.ready.take().map(|(_, image)| image)
    }
}

#[cfg(windows)]
mod inference {
    use super::*;
    use image::{
        ImageFormat, ImageReader,
        imageops::{FilterType, resize},
    };
    use std::io::Cursor;
    use windows::{
        AI::MachineLearning::{
            LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
            LearningModelSession, TensorFloat,
        },
        Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::{HSTRING, Interface},
    };

    const PAD: u32 = 8;
    pub(super) fn graphics_chip() -> bool {
        LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance).is_ok()
    }
    fn message<'a>(input: &mut &'a [u8], tag: u8) -> Result<&'a [u8]> {
        ensure!(input.first() == Some(&tag), "Unexpected ONNX field");
        let bytes = *input;
        let mut len = 0;
        for (shift, &byte) in bytes.iter().skip(1).take(4).enumerate() {
            len |= usize::from(byte & 127) << (7 * shift);
            if byte < 128 {
                let start = shift + 2;
                ensure!(start + len <= input.len(), "Invalid ONNX field length");
                let (field, rest) = bytes[start..].split_at(len);
                *input = rest;
                return Ok(field);
            }
        }
        anyhow::bail!("Invalid ONNX length")
    }
    fn write_header(out: &mut Vec<u8>, tag: u8, mut len: usize) {
        out.push(tag);
        while len >= 128 {
            out.push((len as u8) | 128);
            len >>= 7;
        }
        out.push(len as u8);
    }
    fn write_message(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
        write_header(out, tag, bytes.len());
        out.extend_from_slice(bytes);
    }
    fn windows_graph(bytes: &[u8]) -> Result<Vec<u8>> {
        let mut input = bytes
            .strip_prefix(&[8, 8])
            .ok_or_else(|| anyhow::anyhow!("Expected ONNX IR 8"))?;
        let _producer = message(&mut input, 18)?;
        let _version = message(&mut input, 26)?;
        let mut graph = message(&mut input, 58)?;
        ensure!(input == [66, 2, 16, 17], "Expected ONNX opset 17");
        let mut nodes = Vec::new();
        let mut resized = 0;
        while graph.first() == Some(&10) {
            let node = message(&mut graph, 10)?;
            if !node.windows(8).any(|v| v == b"\x22\x06Resize") {
                write_message(&mut nodes, 10, node);
                continue;
            }
            let mut fields = node;
            let source = message(&mut fields, 10)?;
            ensure!(
                message(&mut fields, 10)?.is_empty(),
                "Expected an empty crop region"
            );
            let scales = message(&mut fields, 10)?;
            let output = message(&mut fields, 18)?;
            let _name = message(&mut fields, 26)?;
            ensure!(message(&mut fields, 34)? == b"Resize", "Expected Resize");
            for value in [b"asymmetric".as_slice(), b"nearest", b"floor"] {
                ensure!(
                    fields.windows(value.len()).any(|s| s == value),
                    "Unsupported sampling"
                );
            }
            let mut nearest = Vec::new();
            write_message(&mut nearest, 10, source);
            write_message(&mut nearest, 10, scales);
            write_message(&mut nearest, 18, output);
            write_message(&mut nearest, 34, b"Resize");
            write_message(&mut nodes, 10, &nearest);
            resized += 1;
        }
        ensure!(
            resized == 2,
            "Expected two nearest-neighbor upsampling stages"
        );
        let mut out = Vec::with_capacity(bytes.len());
        out.extend_from_slice(&[8, 5]);
        write_header(&mut out, 58, nodes.len() + graph.len());
        out.extend_from_slice(&nodes);
        out.extend_from_slice(graph);
        out.extend_from_slice(&[66, 2, 16, 10]);
        Ok(out)
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }

    fn load(bytes: &[u8]) -> Result<LearningModel> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::new()?;
        writer.WriteBytes(bytes)?;
        let count = stream.WriteAsync(&writer.DetachBuffer()?)?.join()?;
        ensure!(count as usize == bytes.len(), "Incomplete model stream");
        stream.Seek(0)?;
        Ok(LearningModel::LoadFromStream(
            &RandomAccessStreamReference::CreateFromStream(&stream)?,
        )?)
    }
    fn luma([r, g, b, _]: [u8; 4]) -> f32 {
        0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
    }
    pub(super) fn upscale(
        weights: &Model,
        image: &[u8],
        direct_x: bool,
        scale: u8,
        job: &Job,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Vec<u8>> {
        let (w, h) = ImageReader::new(Cursor::new(image))
            .with_guessed_format()?
            .into_dimensions()?;
        let (ow, oh) = weights
            .variant
            .size(w, h, scale)
            .ok_or_else(|| anyhow::anyhow!("Page too large"))?;
        let rgb = weights.variant != Variant::Subpixel;
        let tile: u32 = if rgb { 96 } else { 224 };
        let native = u32::from(weights.variant.spec().native);
        let scale = u32::from(scale);
        let core = tile - PAD * 2;
        let out = tile * native;
        let channels = if rgb { 3 } else { 1 };
        let total = (w.div_ceil(core) * h.div_ceil(core)) as usize;
        progress(0, total);
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let _apartment = Apartment;
        let model = if rgb {
            load(&windows_graph(&weights.data)?)?
        } else {
            load(&weights.data)?
        };
        let input = model.InputFeatures()?.GetAt(0)?.Name()?;
        let output = model.OutputFeatures()?.GetAt(0)?.Name()?;
        let device = LearningModelDevice::Create(if direct_x {
            LearningModelDeviceKind::DirectXHighPerformance
        } else {
            LearningModelDeviceKind::Cpu
        })?;
        let session = LearningModelSession::CreateFromModelOnDevice(&model, &device)?;
        ensure!(!job.canceled(), "Canceled");
        let source = image::load_from_memory(image)?.into_rgba8();
        let mut result = resize(&source, ow, oh, FilterType::CatmullRom);
        let mut data = vec![0f32; (tile * tile * channels) as usize];
        let mut upscaled = vec![0f32; (out * out * channels) as usize];
        let mut done = 0;
        for y in (0..h).step_by(core as usize) {
            for x in (0..w).step_by(core as usize) {
                ensure!(!job.canceled(), "Canceled");
                for j in 0..tile {
                    let sy = (y + j).saturating_sub(PAD).min(h - 1);
                    for i in 0..tile {
                        let sx = (x + i).saturating_sub(PAD).min(w - 1);
                        let pixel = source.get_pixel(sx, sy).0;
                        let index = (j * tile + i) as usize;
                        if rgb {
                            for (c, &value) in pixel[..3].iter().enumerate() {
                                data[index + c * (tile * tile) as usize] = f32::from(value) / 255.;
                            }
                        } else {
                            data[index] = luma(pixel) / 255.;
                        }
                    }
                }
                let tensor = TensorFloat::CreateFromShapeArrayAndDataArray(
                    &[1, channels.into(), tile.into(), tile.into()],
                    &data,
                )?;
                let binding = LearningModelBinding::CreateFromSession(&session)?;
                binding.Bind(&input, &tensor)?;
                let evaluation = session.Evaluate(&binding, &HSTRING::new())?;
                ensure!(
                    evaluation.Succeeded()? && !job.canceled(),
                    "Evaluation interrupted"
                );
                let tensor: TensorFloat = evaluation.Outputs()?.Lookup(&output)?.cast()?;
                let values = tensor.GetAsVectorView()?;
                let count = out * out * channels;
                ensure!(
                    values.Size()? == count && values.GetMany(0, &mut upscaled)? == count,
                    "Unexpected model output"
                );
                ensure!(
                    upscaled.iter().all(|v| v.is_finite()),
                    "Invalid model output"
                );
                let sample = |position: u32| {
                    let center = (position as f32 + 0.5) * native as f32 / scale as f32 - 0.5;
                    (
                        (PAD * native + center.floor() as u32) as usize,
                        center.fract(),
                    )
                };
                for j in 0..(h - y).min(core) * scale {
                    let (sy, fy) = sample(j);
                    for i in 0..(w - x).min(core) * scale {
                        let (sx, fx) = sample(i);
                        let value = |c: usize| {
                            let stride = out as usize;
                            let k = (c * stride + sy) * stride + sx;
                            let row = |at: usize| upscaled[at] * (1. - fx) + upscaled[at + 1] * fx;
                            (row(k) * (1. - fy) + row(k + stride) * fy).clamp(0., 1.) * 255.
                        };
                        let pixel = result.get_pixel_mut(x * scale + i, y * scale + j);
                        if rgb {
                            for (c, channel) in pixel.0[..3].iter_mut().enumerate() {
                                *channel = value(c).round() as u8;
                            }
                        } else {
                            let delta = value(0) - luma(pixel.0);
                            for channel in &mut pixel.0[..3] {
                                *channel = (*channel as f32 + delta).round() as u8;
                            }
                        }
                    }
                }
                done += 1;
                progress(done, total);
            }
        }
        ensure!(!job.canceled(), "Canceled");
        let mut encoded = Cursor::new(Vec::new());
        result.write_to(&mut encoded, ImageFormat::Png)?;
        ensure!(!job.canceled(), "Canceled");
        Ok(encoded.into_inner())
    }
}
