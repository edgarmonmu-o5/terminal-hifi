//! ASIO DSD adapter boundary. The host must negotiate an ASIO DSD byte
//! format with a real driver before calling this code in its callback.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Order {
    LsbFirst,
    MsbFirst,
}
pub trait NativeDriver {
    fn negotiate_dsd(&mut self, rate: u32, channels: u16) -> crate::Result<Order>;
    fn stop(&mut self) -> crate::Result<()>;
}
/// Convert canonical DoP words to planar driver bytes without PCM conversion.
/// No marker is sent to the ASIO driver.
pub fn unpack(words: &[i32], planes: &mut [&mut [u8]], order: Order) -> crate::Result<()> {
    let ch = planes.len();
    if ch == 0
        || !words.len().is_multiple_of(ch)
        || planes.iter().any(|v| v.len() != words.len() / ch * 2)
    {
        return Err(crate::AudioError::Unsupported("Longitud ASIO DSD inválida"));
    }
    for (i, w) in words.iter().enumerate() {
        let [_, lo, hi, marker] = w.to_le_bytes();
        if !matches!(marker, 5 | 250) {
            return Err(crate::AudioError::Unsupported("Falta marcador DSD"));
        }
        let pos = i / ch * 2;
        for (k, b) in [hi, lo].into_iter().enumerate() {
            planes[i % ch][pos + k] = if order == Order::LsbFirst {
                b.reverse_bits()
            } else {
                b
            };
        }
    }
    Ok(())
}
#[test]
fn planar() {
    let mut a = [0; 2];
    let mut b = [0; 2];
    unpack(
        &[0x05123400, 0x05567800],
        &mut [&mut a, &mut b],
        Order::MsbFirst,
    )
    .unwrap();
    assert_eq!(a, [0x12, 0x34]);
    assert_eq!(b, [0x56, 0x78]);
}

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(any(windows, test))]
fn write_plane(input: &[i32], channels: usize, channel: usize, kind: i32, out: &mut [u8]) {
    let width = match kind {
        16 | 32 | 33 => 2,
        17 => 3,
        _ => 4,
    };
    for (frame, dst) in input
        .chunks_exact(channels)
        .zip(out.chunks_exact_mut(width))
    {
        let v = frame[channel];
        let bytes = v.to_le_bytes();
        match kind {
            32 => dst.copy_from_slice(&[bytes[2].reverse_bits(), bytes[1].reverse_bits()]),
            33 => dst.copy_from_slice(&[bytes[2], bytes[1]]),
            27 => dst.copy_from_slice(&(v >> 8).to_le_bytes()),
            _ => dst.copy_from_slice(&bytes[4 - width..]),
        }
    }
}
#[test]
fn native_banks_without_markers() {
    let data = [
        0x05123400,
        0x059abc00,
        0xfa567800u32 as i32,
        0xfadef000u32 as i32,
    ];
    let mut bank = [0; 4];
    crate::render_checked(|| write_plane(&data, 2, 0, 33, &mut bank));
    assert_eq!(bank, [0x12, 0x34, 0x56, 0x78]);
    write_plane(&data, 2, 1, 32, &mut bank);
    assert_eq!(bank, [0x9au8, 0xbc, 0xde, 0xf0].map(u8::reverse_bits));
    write_plane(&data, 2, 0, 16, &mut bank);
    assert_eq!(bank, [0x12, 5, 0x56, 0xfa]);
}
