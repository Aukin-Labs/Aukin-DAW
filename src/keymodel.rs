//! Modelo opcional de tonalidad: la red de Korzeniowski y Widmer (ISMIR 2018) que distribuye
//! madmom.
//!
//! Sus pesos son CC BY-NC-SA 4.0 (sin uso comercial), así que no vienen con Aukin: se bajan del
//! repositorio de sus autores si el usuario los pide. El archivo es un `pickle` de Python; aquí
//! solo se leen sus datos, nunca se ejecuta nada de lo que nombra.

use std::collections::HashMap;

use anyhow::{Context, Result, bail, ensure};
use rustfft::{FftPlanner, num_complex::Complex};
use sha2::{Digest, Sha256};

/// Una versión fija del archivo, para saber exactamente qué se lee.
pub const URL: &str = "https://raw.githubusercontent.com/CPJKU/madmom_models/7e3dc1b0cad499792767074d03c38b194b9b0a79/key/2018/key_cnn.pkl";
pub const SHA256: &str = "c58ba553be1048877662a663a2670c0051b3c2c66d109b6042ba722ed0bfc7a6";
pub const BYTES: usize = 2_670_279;
pub const LICENSE_URL: &str = "https://creativecommons.org/licenses/by-nc-sa/4.0/";
pub const FILE_NAME: &str = "key_cnn.pkl";

/// Las salidas de la red: primero las doce mayores desde La y después las doce menores.
const NOTES: [&str; 12] = [
    "La", "La#", "Si", "Do", "Do#", "Re", "Re#", "Mi", "Fa", "Fa#", "Sol", "Sol#",
];

const RATE: u32 = 44_100;
const FRAME: usize = 8192;
/// Cinco cuadros por segundo.
const HOP: usize = RATE as usize / 5;

/// Datos leídos del `pickle`. Las referencias son índices en la lista de valores.
#[derive(Clone, Debug)]
enum Value {
    Int(i64),

    Bytes(Vec<u8>),
    Global(String),
    Tuple(Vec<usize>),
    List(Vec<usize>),
    Dict(Vec<(usize, usize)>),
    /// Lo que se habría construido: su clase, sus argumentos y su estado.
    Object {
        class: usize,
        args: usize,
        state: Option<usize>,
    },
    Other,
}

/// Lee la parte del formato `pickle` (protocolo 2) que usa este archivo.
fn unpickle(data: &[u8]) -> Result<(Vec<Value>, usize)> {
    let mut at = 0;
    let mut take = |count: usize| -> Result<&[u8]> {
        let slice = data.get(at..at + count).context("modelo incompleto")?;
        at += count;
        Ok(slice)
    };
    let mut values: Vec<Value> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut marks: Vec<usize> = Vec::new();
    let mut memo: HashMap<u32, usize> = HashMap::new();
    let push = |values: &mut Vec<Value>, stack: &mut Vec<usize>, value| {
        stack.push(values.len());
        values.push(value);
    };
    let pop = |stack: &mut Vec<usize>| stack.pop().context("modelo dañado");
    loop {
        match take(1)?[0] {
            0x80 => {
                take(1)?;
            }
            b'.' => break,
            b'(' => marks.push(stack.len()),
            b'c' => {
                let mut name = String::new();
                for separator in ['.', ' '] {
                    loop {
                        match take(1)?[0] {
                            b'\n' => break,
                            byte => name.push(char::from(byte)),
                        }
                    }
                    name.push(separator);
                }
                name.pop();
                push(&mut values, &mut stack, Value::Global(name));
            }
            b']' => push(&mut values, &mut stack, Value::List(Vec::new())),
            b'}' => push(&mut values, &mut stack, Value::Dict(Vec::new())),
            b')' => push(&mut values, &mut stack, Value::Tuple(Vec::new())),
            b'N' => push(&mut values, &mut stack, Value::Other),
            code @ (0x88 | 0x89) => {
                push(&mut values, &mut stack, Value::Int(i64::from(code == 0x88)));
            }
            b'K' => {
                let value = Value::Int(i64::from(take(1)?[0]));
                push(&mut values, &mut stack, value);
            }
            b'M' => {
                let value = Value::Int(i64::from(u16::from_le_bytes(take(2)?.try_into()?)));
                push(&mut values, &mut stack, value);
            }
            b'J' => {
                let value = Value::Int(i64::from(i32::from_le_bytes(take(4)?.try_into()?)));
                push(&mut values, &mut stack, value);
            }
            b'G' => {
                // Ningún decimal suelto hace falta.
                take(8)?;
                push(&mut values, &mut stack, Value::Other);
            }
            code @ (b'U' | b'T') => {
                let length = if code == b'U' {
                    usize::from(take(1)?[0])
                } else {
                    u32::from_le_bytes(take(4)?.try_into()?) as usize
                };
                let value = Value::Bytes(take(length)?.to_vec());
                push(&mut values, &mut stack, value);
            }
            b't' => {
                let mark = marks.pop().context("modelo dañado")?;
                ensure!(mark <= stack.len(), "modelo dañado");
                let items = stack.split_off(mark);
                push(&mut values, &mut stack, Value::Tuple(items));
            }
            code @ 0x85..=0x87 => {
                let count = usize::from(code - 0x84);
                ensure!(count <= stack.len(), "modelo dañado");
                let items = stack.split_off(stack.len() - count);
                push(&mut values, &mut stack, Value::Tuple(items));
            }
            b'q' => {
                let key = u32::from(take(1)?[0]);
                memo.insert(key, *stack.last().context("modelo dañado")?);
            }
            b'r' => {
                let key = u32::from_le_bytes(take(4)?.try_into()?);
                memo.insert(key, *stack.last().context("modelo dañado")?);
            }
            b'h' => {
                let key = u32::from(take(1)?[0]);
                stack.push(*memo.get(&key).context("modelo dañado")?);
            }
            b'j' => {
                let key = u32::from_le_bytes(take(4)?.try_into()?);
                stack.push(*memo.get(&key).context("modelo dañado")?);
            }
            b'R' | 0x81 => {
                let args = pop(&mut stack)?;
                let class = pop(&mut stack)?;
                let object = Value::Object {
                    class,
                    args,
                    state: None,
                };
                push(&mut values, &mut stack, object);
            }
            b'b' => {
                let new = pop(&mut stack)?;
                let target = *stack.last().context("modelo dañado")?;
                if let Value::Object { state, .. } = &mut values[target] {
                    *state = Some(new);
                }
            }
            b's' => {
                let value = pop(&mut stack)?;
                let key = pop(&mut stack)?;
                let target = *stack.last().context("modelo dañado")?;
                if let Value::Dict(items) = &mut values[target] {
                    items.push((key, value));
                }
            }
            code @ (b'u' | b'e') => {
                let mark = marks.pop().context("modelo dañado")?;
                ensure!(mark >= 1 && mark <= stack.len(), "modelo dañado");
                let added = stack.split_off(mark);
                match &mut values[stack[mark - 1]] {
                    Value::Dict(items) if code == b'u' => {
                        items.extend(added.as_chunks::<2>().0.iter().map(|&[k, v]| (k, v)));
                    }
                    Value::List(items) if code == b'e' => items.extend(added),
                    _ => bail!("modelo dañado"),
                }
            }
            code => bail!("instrucción desconocida en el modelo: {code}"),
        }
    }
    let root = pop(&mut stack)?;
    Ok((values, root))
}

/// Un arreglo de numpy de decimales, con sus dimensiones, en orden de filas.
struct Array {
    shape: Vec<usize>,
    data: Vec<f32>,
}

/// Reordena un arreglo guardado por columnas (el primer índice cambia más rápido).
fn by_rows(shape: &[usize], data: &[f32]) -> Vec<f32> {
    (0..data.len())
        .map(|mut index| {
            let (mut source, mut stride) = (0, data.len());
            for &size in shape.iter().rev() {
                stride /= size;
                source += (index % size) * stride;
                index /= size;
            }
            data[source]
        })
        .collect()
}

struct Pickle(Vec<Value>);

impl Pickle {
    fn tuple(&self, at: usize) -> Result<&[usize]> {
        match &self.0[at] {
            Value::Tuple(items) => Ok(items),
            _ => bail!("se esperaba una tupla en el modelo"),
        }
    }

    fn int(&self, at: usize) -> Result<usize> {
        match self.0[at] {
            Value::Int(value) => Ok(usize::try_from(value)?),
            _ => bail!("se esperaba un entero en el modelo"),
        }
    }

    fn class(&self, at: usize) -> Result<&str> {
        match self.0[at] {
            Value::Object { class, .. } => match &self.0[class] {
                Value::Global(name) => Ok(name),
                _ => bail!("modelo dañado"),
            },
            _ => bail!("se esperaba un objeto en el modelo"),
        }
    }

    /// Un atributo de un objeto de Python.
    fn attribute(&self, object: usize, name: &str) -> Result<usize> {
        if let Value::Object {
            state: Some(state), ..
        } = self.0[object]
            && let Value::Dict(items) = &self.0[state]
        {
            for &(key, value) in items {
                if matches!(&self.0[key], Value::Bytes(bytes) if bytes == name.as_bytes()) {
                    return Ok(value);
                }
            }
        }
        bail!("al modelo le falta «{name}»")
    }

    fn array(&self, object: usize, name: &str) -> Result<Array> {
        let at = self.attribute(object, name)?;
        let Value::Object {
            state: Some(state), ..
        } = self.0[at]
        else {
            bail!("«{name}» no es un arreglo");
        };
        // (versión, dimensiones, tipo, si va por columnas, bytes).
        let &[_, shape, kind, by_columns, bytes] = self.tuple(state)? else {
            bail!("«{name}» no es un arreglo");
        };
        let Value::Object { args, .. } = self.0[kind] else {
            bail!("«{name}» no tiene tipo");
        };
        let kind = *self.tuple(args)?.first().context("tipo vacío")?;
        ensure!(
            matches!(&self.0[kind], Value::Bytes(k) if k == b"f4"),
            "«{name}» no es de decimales de 32 bits"
        );
        let shape: Vec<usize> = self
            .tuple(shape)?
            .iter()
            .map(|d| self.int(*d))
            .collect::<Result<_>>()?;
        let Value::Bytes(bytes) = &self.0[bytes] else {
            bail!("«{name}» no tiene datos");
        };
        let mut data: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        ensure!(
            data.len() == shape.iter().product::<usize>(),
            "«{name}» tiene un tamaño inesperado"
        );
        // Numpy puede guardar por columnas: aquí todo queda por filas.
        if self.int(by_columns)? == 1 {
            data = by_rows(&shape, &data);
        }
        Ok(Array { shape, data })
    }
}

enum Layer {
    Pad(usize),
    /// Pesos `[entradas, salidas, alto, ancho]`.
    Convolution(Array),
    BatchNorm {
        mean: Vec<f32>,
        scale: Vec<f32>,
        beta: Vec<f32>,
    },
    MaxPool,
    Average,
}

/// Capas de datos: `planes` imágenes de `rows` (tiempo) por `cols` (frecuencia).
struct Tensor {
    planes: usize,
    rows: usize,
    cols: usize,
    data: Vec<f32>,
}

impl Layer {
    fn apply(&self, input: Tensor) -> Result<Tensor> {
        let Tensor {
            planes,
            rows,
            cols,
            mut data,
        } = input;
        let area = rows * cols;
        Ok(match self {
            Layer::Pad(width) => {
                let (new_rows, new_cols) = (rows + 2 * width, cols + 2 * width);
                let mut out = vec![0.0; planes * new_rows * new_cols];
                for (i, row) in data.chunks_exact(cols).enumerate() {
                    let (plane, y) = (i / rows, i % rows);
                    let start = (plane * new_rows + y + width) * new_cols + width;
                    out[start..start + cols].copy_from_slice(row);
                }
                Tensor {
                    planes,
                    rows: new_rows,
                    cols: new_cols,
                    data: out,
                }
            }
            Layer::Convolution(weights) => {
                let &[inputs, outputs, height, width] = weights.shape.as_slice() else {
                    bail!("convolución con dimensiones inesperadas");
                };
                ensure!(
                    inputs == planes && rows >= height && cols >= width,
                    "la canción es demasiado corta para el modelo"
                );
                let (new_rows, new_cols) = (rows - height + 1, cols - width + 1);
                let mut out = vec![0.0f32; outputs * new_rows * new_cols];
                for (input, plane) in data.chunks_exact(area).enumerate() {
                    for (output, result) in out.chunks_exact_mut(new_rows * new_cols).enumerate() {
                        let first = (input * outputs + output) * height * width;
                        let kernel = &weights.data[first..first + height * width];
                        for y in 0..height {
                            for x in 0..width {
                                // Es una convolución: el núcleo se recorre al revés.
                                let weight = kernel[(height - 1 - y) * width + (width - 1 - x)];
                                for (row, line) in result.chunks_exact_mut(new_cols).enumerate() {
                                    let start = (row + y) * cols + x;
                                    for (sum, value) in
                                        line.iter_mut().zip(&plane[start..start + new_cols])
                                    {
                                        *sum += weight * value;
                                    }
                                }
                            }
                        }
                    }
                }
                Tensor {
                    planes: outputs,
                    rows: new_rows,
                    cols: new_cols,
                    data: out,
                }
            }
            Layer::BatchNorm { mean, scale, beta } => {
                ensure!(mean.len() == planes, "normalización inesperada");
                for (i, plane) in data.chunks_exact_mut(area).enumerate() {
                    for value in plane {
                        let x = (*value - mean[i]) * scale[i] + beta[i];
                        // ELU.
                        *value = if x < 0.0 { x.exp_m1() } else { x };
                    }
                }
                Tensor {
                    planes,
                    rows,
                    cols,
                    data,
                }
            }
            Layer::MaxPool => {
                let (new_rows, new_cols) = (rows / 2, cols / 2);
                let mut out = Vec::with_capacity(planes * new_rows * new_cols);
                for plane in data.chunks_exact(area) {
                    for y in 0..new_rows {
                        for x in 0..new_cols {
                            let at = 2 * y * cols + 2 * x;
                            out.push(
                                plane[at]
                                    .max(plane[at + 1])
                                    .max(plane[at + cols])
                                    .max(plane[at + cols + 1]),
                            );
                        }
                    }
                }
                Tensor {
                    planes,
                    rows: new_rows,
                    cols: new_cols,
                    data: out,
                }
            }
            Layer::Average => Tensor {
                planes,
                rows: 1,
                cols: 1,
                data: data
                    .chunks_exact(area)
                    .map(|p| p.iter().sum::<f32>() / area as f32)
                    .collect(),
            },
        })
    }
}

/// Qué casillas de la transformada suma cada banda y con cuánto peso.
type Band = (usize, Vec<f32>);

/// Bandas triangulares de un cuarto de tono entre 65 y 2100 Hz, como las arma madmom.
fn filterbank() -> Vec<Band> {
    let step = f64::from(RATE) / FRAME as f64;
    let first = (24.0 * (65.0f64 / 440.0).log2()).floor() as i32;
    let last = (24.0 * (2100.0f64 / 440.0).log2()).ceil() as i32;
    let mut bins: Vec<usize> = (first..last)
        .map(|i| 440.0 * (f64::from(i) / 24.0).exp2())
        .filter(|hz| (65.0..=2100.0).contains(hz))
        // La casilla más cercana.
        .map(|hz| (hz / step).round() as usize)
        .collect();
    bins.dedup();
    bins.windows(3)
        .map(|w| {
            let (mut start, mut center, mut stop) = (w[0], w[1], w[2]);
            if stop - start < 2 {
                (center, stop) = (start, start + 1);
            }
            (center, stop, start) = (center - start, stop - start, start);
            let rise = (0..center).map(|i| i as f32 / center as f32);
            let fall = (0..stop - center).map(|i| 1.0 - i as f32 / (stop - center) as f32);
            let mut filter: Vec<f32> = rise.chain(fall).collect();
            let sum: f32 = filter.iter().sum();
            filter.iter_mut().for_each(|v| *v /= sum);
            (start, filter)
        })
        .collect()
}

/// El espectrograma que espera la red: una fila por cuadro.
fn spectrogram(mono: &[f32]) -> Tensor {
    let bands = filterbank();
    // Ventana de Hann simétrica.
    let window: Vec<f32> = (0..FRAME)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / (FRAME - 1) as f64;
            (0.5 - 0.5 * angle.cos()) as f32
        })
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let rows = mono.len().div_ceil(HOP);
    let mut data = Vec::with_capacity(rows * bands.len());
    let mut buffer = vec![Complex::default(); FRAME];
    for row in 0..rows {
        // Cada cuadro va centrado en su instante; lo que cae fuera es silencio.
        let start = (row * HOP) as isize - (FRAME / 2) as isize;
        for (i, (out, w)) in buffer.iter_mut().zip(&window).enumerate() {
            let sample = usize::try_from(start + i as isize)
                .ok()
                .and_then(|at| mono.get(at))
                .copied()
                .unwrap_or(0.0);
            *out = Complex::new(sample * w, 0.0);
        }
        fft.process(&mut buffer);
        for (first, filter) in &bands {
            let sum: f32 = filter
                .iter()
                .zip(&buffer[*first..])
                .map(|(weight, bin)| weight * bin.norm())
                .sum();
            data.push((1.0 + sum).log10());
        }
    }
    Tensor {
        planes: 1,
        rows,
        cols: bands.len(),
        data,
    }
}

pub struct Model(Vec<Layer>);

#[derive(Clone, Debug)]
pub struct Key {
    /// La más probable, p. ej. «Mi menor».
    pub name: String,
    pub probability: f32,
    pub alternative: String,
    pub alternative_probability: f32,
}

fn label(class: usize) -> String {
    let mode = if class < 12 { "mayor" } else { "menor" };
    format!("{} {mode}", NOTES[class % 12])
}

impl Model {
    /// Solo acepta el archivo exacto de `URL`.
    pub fn load(data: &[u8]) -> Result<Self> {
        let sum: String = Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        ensure!(sum == SHA256, "el archivo del modelo no es el esperado");
        let (values, root) = unpickle(data)?;
        let pickle = Pickle(values);
        let list = pickle.attribute(root, "layers")?;
        let Value::List(layers) = &pickle.0[list] else {
            bail!("el modelo no tiene capas");
        };
        let mut out = Vec::with_capacity(layers.len());
        for &layer in layers {
            let kind = pickle.class(layer)?;
            out.push(match kind.rsplit('.').next().unwrap_or_default() {
                "PadLayer" => Layer::Pad(pickle.int(pickle.attribute(layer, "width")?)?),
                "ConvolutionalLayer" => Layer::Convolution(pickle.array(layer, "weights")?),
                "BatchNormLayer" => {
                    let gamma = pickle.array(layer, "gamma")?.data;
                    let inverse = pickle.array(layer, "inv_std")?.data;
                    Layer::BatchNorm {
                        mean: pickle.array(layer, "mean")?.data,
                        scale: gamma.iter().zip(&inverse).map(|(a, b)| a * b).collect(),
                        beta: pickle.array(layer, "beta")?.data,
                    }
                }
                "MaxPoolLayer" => Layer::MaxPool,
                "AverageLayer" => Layer::Average,
                other => bail!("capa desconocida: {other}"),
            });
        }
        Ok(Self(out))
    }

    /// `mono` a `rate` Hz: la mezcla completa de la canción.
    pub fn detect(&self, mono: &[f32], rate: u32) -> Result<Key> {
        ensure!(!mono.is_empty(), "no hay audio que analizar");
        // Solo importa hasta 2100 Hz: interpolar en línea recta basta.
        let length = (mono.len() as u64 * u64::from(RATE) / u64::from(rate)) as usize;
        let resampled: Vec<f32> = (0..length)
            .map(|i| {
                let at = i as f64 * f64::from(rate) / f64::from(RATE);
                let index = at as usize;
                let (a, b) = (
                    mono[index.min(mono.len() - 1)],
                    mono[(index + 1).min(mono.len() - 1)],
                );
                a + (b - a) * at.fract() as f32
            })
            .collect();
        let mut tensor = spectrogram(&resampled);
        for layer in &self.0 {
            tensor = layer.apply(tensor)?;
        }
        ensure!(
            tensor.data.len() == 24,
            "el modelo dio una salida inesperada"
        );
        let total: f32 = tensor.data.iter().map(|v| v.exp()).sum();
        let mut ranked: Vec<(usize, f32)> = tensor
            .data
            .iter()
            .map(|v| v.exp() / total)
            .enumerate()
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(Key {
            name: label(ranked[0].0),
            probability: ranked[0].1,
            alternative: label(ranked[1].0),
            alternative_probability: ranked[1].1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_any_other_file() {
        assert!(Model::load(b"\x80\x02}q\x00.").is_err());
    }

    #[test]
    fn reads_the_pickle_subset() {
        // {'a': (1, 2)}
        let (values, root) = unpickle(b"\x80\x02}q\x00U\x01aK\x01K\x02\x86s.").unwrap();
        let Value::Dict(items) = &values[root] else {
            panic!("no es un diccionario");
        };
        assert_eq!(items.len(), 1);
        assert!(unpickle(b"\x80\x02e.").is_err());
    }

    #[test]
    fn column_order_becomes_row_order() {
        // [[1, 2, 3], [4, 5, 6]] guardado por columnas.
        let data = by_rows(&[2, 3], &[1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);
        assert_eq!(data, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn bands_cover_the_range_the_model_was_trained_on() {
        assert_eq!(filterbank().len(), 105);
    }
}
