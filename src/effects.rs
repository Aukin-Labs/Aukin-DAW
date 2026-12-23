//! Efectos en tiempo real: ecualizador, compresor, chorus, delay y reverb. El estado se crea
//! fuera del hilo de audio y dentro de él no se pide memoria.

use std::f32::consts::TAU;

use crate::model::{Chorus, Compressor, Delay, Effects, Eq3, Reverb};

const MAX_DELAY_SECONDS: f32 = 2.0;
const MAX_CHORUS_SECONDS: f32 = 0.05;
/// Afinaciones de Freeverb a 44,1 kHz; el canal derecho va desplazado para abrir el estéreo.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

/// Evita los números subnormales, que hacen muy lentas las colas al apagarse.
fn flush(value: f32) -> f32 {
    if value.abs() < 1e-15 { 0.0 } else { value }
}

/// Filtro biquad (fórmulas de Robert Bristow-Johnson), forma directa II transpuesta.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

#[derive(Clone, Copy)]
enum Shape {
    HighPass,
    LowShelf,
    Peak,
    HighShelf,
}

impl Biquad {
    fn set(&mut self, shape: Shape, rate: f32, hz: f32, db: f32, q: f32) {
        let w = TAU * hz.clamp(10.0, rate * 0.45) / rate;
        let (sin, cos) = w.sin_cos();
        let a = 10f32.powf(db.clamp(-24.0, 24.0) / 40.0);
        let alpha = sin / (2.0 * q.clamp(0.1, 10.0));
        let shelf = 2.0 * a.sqrt() * alpha;
        let (b, d) = match shape {
            Shape::HighPass => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            Shape::LowShelf => (
                [
                    a * ((a + 1.0) - (a - 1.0) * cos + shelf),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - shelf),
                ],
                [
                    (a + 1.0) + (a - 1.0) * cos + shelf,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - shelf,
                ],
            ),
            Shape::HighShelf => (
                [
                    a * ((a + 1.0) + (a - 1.0) * cos + shelf),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - shelf),
                ],
                [
                    (a + 1.0) - (a - 1.0) * cos + shelf,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - shelf,
                ],
            ),
        };
        self.b = b.map(|x| x / d[0]);
        self.a = [d[1] / d[0], d[2] / d[0]];
    }

    fn process(&mut self, frame: &mut [f32; 2]) {
        for (x, z) in frame.iter_mut().zip(&mut self.z) {
            let y = self.b[0] * *x + z[0];
            z[0] = flush(self.b[1] * *x - self.a[0] * y + z[1]);
            z[1] = flush(self.b[2] * *x - self.a[1] * y);
            *x = y;
        }
    }
}

/// Línea de retardo circular.
struct Line {
    buffer: Vec<[f32; 2]>,
    at: usize,
}

impl Line {
    fn new(frames: usize) -> Self {
        Self {
            buffer: vec![[0.0; 2]; frames.max(2)],
            at: 0,
        }
    }

    fn push(&mut self, frame: [f32; 2]) {
        self.at = (self.at + 1) % self.buffer.len();
        self.buffer[self.at] = frame;
    }

    /// El canal `channel` de hace `delay` cuadros (con fracción); 0 = el último escrito.
    fn read(&self, delay: f32, channel: usize) -> f32 {
        let len = self.buffer.len();
        let delay = delay.clamp(0.0, (len - 2) as f32);
        let whole = delay as usize;
        let t = delay - whole as f32;
        let a = self.buffer[(self.at + len - whole) % len][channel];
        let b = self.buffer[(self.at + len - whole - 1) % len][channel];
        a + (b - a) * t
    }

    fn clear(&mut self) {
        self.buffer.fill([0.0; 2]);
    }
}

/// Un filtro peine o pasa-todo de la reverb, mono.
struct Tank {
    buffer: Vec<f32>,
    at: usize,
    low: f32,
}

impl Tank {
    fn new(frames: usize) -> Self {
        Self {
            buffer: vec![0.0; frames.max(1)],
            at: 0,
            low: 0.0,
        }
    }

    fn comb(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let out = self.buffer[self.at];
        self.low = flush(out * (1.0 - damping) + self.low * damping);
        self.buffer[self.at] = input + self.low * feedback;
        self.at = (self.at + 1) % self.buffer.len();
        out
    }

    fn allpass(&mut self, input: f32) -> f32 {
        let delayed = self.buffer[self.at];
        self.buffer[self.at] = flush(input + delayed * 0.5);
        self.at = (self.at + 1) % self.buffer.len();
        delayed - input
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.low = 0.0;
    }
}

/// Todo lo que los efectos de una pista recuerdan de un bloque al siguiente.
pub struct State {
    rate: f32,
    filters: [Biquad; 4],
    /// Reducción actual del compresor, en dB.
    envelope: f32,
    chorus: Line,
    phase: f32,
    delay: Line,
    combs: [Vec<Tank>; 2],
    allpasses: [Vec<Tank>; 2],
}

impl State {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        let tank = |base: usize, side: usize| {
            Tank::new(((base + side * SPREAD) as f32 * rate / 44_100.0) as usize)
        };
        Self {
            rate,
            filters: Default::default(),
            envelope: 0.0,
            chorus: Line::new((MAX_CHORUS_SECONDS * rate) as usize),
            phase: 0.0,
            delay: Line::new((MAX_DELAY_SECONDS * rate) as usize + 2),
            combs: std::array::from_fn(|side| COMBS.iter().map(|&n| tank(n, side)).collect()),
            allpasses: std::array::from_fn(|side| {
                ALLPASSES.iter().map(|&n| tank(n, side)).collect()
            }),
        }
    }

    /// Olvida las colas: al saltar a otro punto no debe sonar lo anterior.
    pub fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.z = Default::default();
        }
        self.envelope = 0.0;
        self.phase = 0.0;
        self.chorus.clear();
        self.delay.clear();
        self.combs
            .iter_mut()
            .chain(&mut self.allpasses)
            .flatten()
            .for_each(Tank::clear);
    }

    pub fn process(&mut self, fx: &Effects, buffer: &mut [[f32; 2]]) {
        if fx.eq.on {
            self.eq(&fx.eq, buffer);
        }
        if fx.compressor.on {
            self.compress(&fx.compressor, buffer);
        }
        if fx.chorus.on {
            self.chorus(&fx.chorus, buffer);
        }
        if fx.delay.on {
            self.echo(&fx.delay, buffer);
        }
        if fx.reverb.on {
            self.reverb(&fx.reverb, buffer);
        }
    }

    fn eq(&mut self, eq: &Eq3, buffer: &mut [[f32; 2]]) {
        let rate = self.rate;
        let [cut, low, mid, high] = &mut self.filters;
        low.set(Shape::LowShelf, rate, eq.low_hz, eq.low_db, 0.707);
        mid.set(Shape::Peak, rate, eq.mid_hz, eq.mid_db, eq.mid_q);
        high.set(Shape::HighShelf, rate, eq.high_hz, eq.high_db, 0.707);
        let cutting = eq.low_cut_hz >= 10.0;
        if cutting {
            cut.set(Shape::HighPass, rate, eq.low_cut_hz, 0.0, 0.707);
        }
        for frame in buffer {
            if cutting {
                cut.process(frame);
            }
            low.process(frame);
            mid.process(frame);
            high.process(frame);
        }
    }

    fn compress(&mut self, c: &Compressor, buffer: &mut [[f32; 2]]) {
        let coefficient = |ms: f32| (-1.0 / (ms.max(0.1) / 1000.0 * self.rate)).exp();
        let (attack, release) = (coefficient(c.attack_ms), coefficient(c.release_ms));
        let slope = 1.0 - 1.0 / c.ratio.max(1.0);
        for frame in buffer {
            // Un mismo ajuste para los dos canales, para no mover la imagen estéreo.
            let level = frame[0].abs().max(frame[1].abs()).max(1e-6);
            let over = (20.0 * level.log10() - c.threshold_db).max(0.0);
            let target = over * slope;
            let smooth = if target > self.envelope {
                attack
            } else {
                release
            };
            self.envelope = flush(target + (self.envelope - target) * smooth);
            let gain = 10f32.powf((c.makeup_db - self.envelope) / 20.0);
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }

    fn chorus(&mut self, c: &Chorus, buffer: &mut [[f32; 2]]) {
        let rate = self.rate;
        let step = c.rate_hz.clamp(0.0, 10.0) / rate;
        let depth = c.depth_ms.clamp(0.0, 10.0) / 1000.0 * rate;
        let base = 0.012 * rate;
        let mix = c.mix.clamp(0.0, 1.0);
        for frame in buffer {
            self.chorus.push(*frame);
            self.phase = (self.phase + step).fract();
            for (side, x) in frame.iter_mut().enumerate() {
                // Dos voces en contrafase, desfasadas entre canales.
                let phase = (self.phase + side as f32 * 0.25) * TAU;
                let a = self.chorus.read(base + depth * phase.sin(), side);
                let b = self.chorus.read(base * 1.6 - depth * phase.sin(), side);
                *x = *x * (1.0 - mix) + 0.5 * (a + b) * mix;
            }
        }
    }

    fn echo(&mut self, d: &Delay, buffer: &mut [[f32; 2]]) {
        let frames = d.time_ms.clamp(1.0, MAX_DELAY_SECONDS * 1000.0) / 1000.0 * self.rate;
        let feedback = d.feedback.clamp(0.0, 0.9);
        let mix = d.mix.clamp(0.0, 1.0);
        for frame in buffer {
            // Se lee antes de escribir: la última muestra escrita está a un cuadro.
            let wet: [f32; 2] = std::array::from_fn(|side| self.delay.read(frames - 1.0, side));
            self.delay.push(std::array::from_fn(|side| {
                flush(frame[side] + wet[side] * feedback)
            }));
            for (x, wet) in frame.iter_mut().zip(wet) {
                *x += wet * mix;
            }
        }
    }

    fn reverb(&mut self, r: &Reverb, buffer: &mut [[f32; 2]]) {
        let feedback = 0.7 + 0.28 * r.size.clamp(0.0, 1.0);
        let damping = 0.4 * r.damping.clamp(0.0, 1.0);
        let mix = r.mix.clamp(0.0, 1.0);
        for frame in buffer {
            let input = (frame[0] + frame[1]) * 0.015;
            for (side, x) in frame.iter_mut().enumerate() {
                let mut wet = 0.0;
                for comb in &mut self.combs[side] {
                    wet += comb.comb(input, feedback, damping);
                }
                for allpass in &mut self.allpasses[side] {
                    wet = allpass.allpass(wet);
                }
                *x = *x * (1.0 - mix) + wet * mix * 3.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(hz: f32, frames: usize) -> Vec<[f32; 2]> {
        (0..frames)
            .map(|i| {
                let v = 0.5 * (TAU * hz * i as f32 / RATE as f32).sin();
                [v, v]
            })
            .collect()
    }

    fn rms(x: &[[f32; 2]]) -> f32 {
        (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn run(fx: &Effects, mut x: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
        let mut state = State::new(RATE);
        for block in x.chunks_mut(480) {
            state.process(fx, block);
        }
        assert!(x.iter().flatten().all(|s| s.is_finite() && s.abs() < 4.0));
        x
    }

    #[test]
    fn everything_off_leaves_the_audio_alone() {
        let x = sine(440.0, 4800);
        assert_eq!(run(&Effects::default(), x.clone()), x);
    }

    #[test]
    fn eq_boosts_only_its_band() {
        let mut fx = Effects::default();
        fx.eq.on = true;
        fx.eq.high_db = 12.0;
        let gain = |hz| {
            let x = sine(hz, 48_000);
            rms(&run(&fx, x.clone())[4800..]) / rms(&x[4800..])
        };
        assert!(gain(12_000.0) > 3.5, "agudos {}", gain(12_000.0));
        assert!((gain(200.0) - 1.0).abs() < 0.05, "graves {}", gain(200.0));
        fx.eq.high_db = 0.0;
        fx.eq.low_cut_hz = 200.0;
        let x = sine(40.0, 48_000);
        assert!(rms(&run(&fx, x.clone())[4800..]) < 0.1 * rms(&x[4800..]));
    }

    #[test]
    fn compressor_turns_down_what_passes_the_threshold() {
        let fx = Effects {
            compressor: Compressor {
                on: true,
                threshold_db: -26.0,
                ratio: 4.0,
                attack_ms: 1.0,
                release_ms: 200.0,
                makeup_db: 0.0,
            },
            ..Effects::default()
        };
        let x = sine(440.0, 48_000);
        // Pico en -6 dB: 20 dB sobre el umbral, de los que quedan 5.
        let out = run(&fx, x.clone());
        let db = 20.0 * (rms(&out[24_000..]) / rms(&x[24_000..])).log10();
        assert!((db + 15.0).abs() < 1.5, "{db} dB");
    }

    #[test]
    fn delay_and_reverb_keep_sounding_after_the_audio() {
        let mut click = vec![[0.0f32; 2]; 96_000];
        click[0] = [1.0, 1.0];
        let fx = Effects {
            delay: Delay {
                on: true,
                time_ms: 250.0,
                feedback: 0.5,
                mix: 1.0,
            },
            ..Effects::default()
        };
        let out = run(&fx, click.clone());
        assert!((out[12_000][0] - 1.0).abs() < 1e-3 && (out[24_000][0] - 0.5).abs() < 1e-3);

        let mut fx = Effects::default();
        fx.reverb.on = true;
        let out = run(&fx, click.clone());
        assert!(rms(&out[24_000..48_000]) > 1e-5);
        let mut state = State::new(RATE);
        state.process(&fx, &mut click.clone());
        state.reset();
        let mut silence = vec![[0.0f32; 2]; 4800];
        state.process(&fx, &mut silence);
        assert!(silence.iter().flatten().all(|s| *s == 0.0));
    }

    #[test]
    fn chorus_changes_the_sound_without_making_it_louder() {
        let mut fx = Effects::default();
        fx.chorus.on = true;
        let x = sine(440.0, 48_000);
        let out = run(&fx, x.clone());
        let change: Vec<[f32; 2]> = out
            .iter()
            .zip(&x)
            .map(|(a, b)| [a[0] - b[0], 0.0])
            .collect();
        assert!(rms(&change[4800..]) > 0.05);
        assert!(rms(&out[4800..]) < rms(&x[4800..]) * 1.1);
    }
}
