//! The fingerprint of a song: what it sounds like, in a short text. AcoustID
//! knows millions of them. The sound itself never leaves the computer.

use std::fs::File;
use std::path::Path;

use lofty::file::AudioFile;
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub struct Print {
    /// How long the whole song is.
    pub seconds: u64,
    pub text: String,
}

/// AcoustID compares the first two minutes.
const LISTEN: u64 = 120;

pub fn print(path: &Path) -> Option<Print> {
    let seconds = lofty::read_from_path(path)
        .ok()?
        .properties()
        .duration()
        .as_secs();
    let file = MediaSourceStream::new(Box::new(File::open(path).ok()?), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(&crate::scan::ending(path));
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            file,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .ok()?;

    let config = Configuration::preset_test2();
    let mut printer = Fingerprinter::new(&config);
    let mut left = None;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            // One broken piece does not spoil the song.
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *sound.spec();
        let channels = spec.channels.count();
        if left.is_none() {
            printer.start(spec.rate, channels as u32).ok()?;
        }
        let left = left.get_or_insert(LISTEN * u64::from(spec.rate) * channels as u64);
        let mut samples = SampleBuffer::<i16>::new(sound.capacity() as u64, spec);
        samples.copy_interleaved_ref(sound);
        let take = samples.samples().len().min(*left as usize);
        printer.consume(&samples.samples()[..take]);
        *left -= take as u64;
        if *left == 0 {
            break;
        }
    }
    left?;
    printer.finish();
    let bytes = FingerprintCompressor::from(&config).compress(printer.fingerprint());
    (seconds > 0 && !printer.fingerprint().is_empty()).then(|| Print {
        seconds,
        text: base64(&bytes),
    })
}

/// The kind of base64 that fits in an address, without `=` at the end.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let number = (0..3).fold(0u32, |number, at| {
            number << 8 | u32::from(three.get(at).copied().unwrap_or(0))
        });
        for at in 0..=three.len() {
            out.push(LETTERS[(number >> (18 - 6 * at)) as usize & 63] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_for_addresses() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg");
        assert_eq!(base64(b"fo"), "Zm8");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xfb, 0xff]), "-_8");
    }

    /// Compares with `fpcalc`, the program of AcoustID itself. Give the file
    /// and what fpcalc printed: `SORTWIZ_SONG=x.wav SORTWIZ_PRINT=AQAA...`.
    #[test]
    #[ignore = "needs a song and the output of fpcalc"]
    fn the_same_as_fpcalc() {
        let print = print(Path::new(&std::env::var("SORTWIZ_SONG").unwrap())).unwrap();
        assert_eq!(print.text, std::env::var("SORTWIZ_PRINT").unwrap());
    }
}
