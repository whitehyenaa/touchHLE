/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! CommonCrypto `CCCrypt` (AES only, ECB/CBC, optional PKCS7 padding).
//!
//! ponytail: plain table-free AES, not constant-time. Fine for games that
//! obfuscate save data; add other algorithms when an app asks for them.

use crate::cpu::Cpu;
use crate::mem::{ConstPtr, GuestUSize, MutPtr, Ptr};
use crate::Environment;

const K_CC_SUCCESS: i32 = 0;
const K_CC_PARAM_ERROR: i32 = -4300;
const K_CC_BUFFER_TOO_SMALL: i32 = -4301;
const K_CC_DECODE_ERROR: i32 = -4304;
const K_CC_UNIMPLEMENTED: i32 = -4305;
const K_CC_OPTION_PKCS7: u32 = 1;
const K_CC_OPTION_ECB: u32 = 2;

fn xtime(b: u8) -> u8 {
    (b << 1) ^ if b & 0x80 != 0 { 0x1b } else { 0 }
}

fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    p
}

fn sboxes() -> ([u8; 256], [u8; 256]) {
    let mut sbox = [0u8; 256];
    let mut inv = [0u8; 256];
    for i in 0..256u16 {
        // Multiplicative inverse by brute force (256*256, done once per call).
        let x = (1..256u16)
            .find(|&y| gmul(i as u8, y as u8) == 1)
            .unwrap_or(0) as u8;
        let s =
            x ^ x.rotate_left(1) ^ x.rotate_left(2) ^ x.rotate_left(3) ^ x.rotate_left(4) ^ 0x63;
        sbox[i as usize] = s;
        inv[s as usize] = i as u8;
    }
    (sbox, inv)
}

struct Aes {
    sbox: [u8; 256],
    inv: [u8; 256],
    round_keys: Vec<[u8; 16]>,
}

impl Aes {
    fn new(key: &[u8]) -> Option<Aes> {
        let nk = match key.len() {
            16 | 24 | 32 => key.len() / 4,
            _ => return None,
        };
        let (sbox, inv) = sboxes();
        let rounds = nk + 6;
        let mut w: Vec<[u8; 4]> = key.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        let mut rcon = 1u8;
        for i in nk..4 * (rounds + 1) {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [
                    sbox[t[1] as usize] ^ rcon,
                    sbox[t[2] as usize],
                    sbox[t[3] as usize],
                    sbox[t[0] as usize],
                ];
                rcon = xtime(rcon);
            } else if nk > 6 && i % nk == 4 {
                t = t.map(|b| sbox[b as usize]);
            }
            let prev = w[i - nk];
            w.push([
                prev[0] ^ t[0],
                prev[1] ^ t[1],
                prev[2] ^ t[2],
                prev[3] ^ t[3],
            ]);
        }
        let round_keys = w
            .chunks(4)
            .map(|c| {
                let mut k = [0u8; 16];
                for (j, word) in c.iter().enumerate() {
                    k[4 * j..4 * j + 4].copy_from_slice(word);
                }
                k
            })
            .collect();
        Some(Aes {
            sbox,
            inv,
            round_keys,
        })
    }

    fn add_key(s: &mut [u8; 16], k: &[u8; 16]) {
        s.iter_mut().zip(k).for_each(|(a, b)| *a ^= b);
    }

    fn encrypt(&self, s: &mut [u8; 16]) {
        let n = self.round_keys.len() - 1;
        Self::add_key(s, &self.round_keys[0]);
        for r in 1..=n {
            let mut t = [0u8; 16];
            for c in 0..4 {
                for row in 0..4 {
                    t[4 * c + row] = self.sbox[s[4 * ((c + row) % 4) + row] as usize];
                }
            }
            if r != n {
                for c in 0..4 {
                    let a = [t[4 * c], t[4 * c + 1], t[4 * c + 2], t[4 * c + 3]];
                    for row in 0..4 {
                        t[4 * c + row] = gmul(a[row], 2)
                            ^ gmul(a[(row + 1) % 4], 3)
                            ^ a[(row + 2) % 4]
                            ^ a[(row + 3) % 4];
                    }
                }
            }
            *s = t;
            Self::add_key(s, &self.round_keys[r]);
        }
    }

    fn decrypt(&self, s: &mut [u8; 16]) {
        let n = self.round_keys.len() - 1;
        Self::add_key(s, &self.round_keys[n]);
        for r in (0..n).rev() {
            let mut t = [0u8; 16];
            for c in 0..4 {
                for row in 0..4 {
                    t[4 * ((c + row) % 4) + row] = self.inv[s[4 * c + row] as usize];
                }
            }
            Self::add_key(&mut t, &self.round_keys[r]);
            if r != 0 {
                for c in 0..4 {
                    let a = [t[4 * c], t[4 * c + 1], t[4 * c + 2], t[4 * c + 3]];
                    for row in 0..4 {
                        t[4 * c + row] = gmul(a[row], 14)
                            ^ gmul(a[(row + 1) % 4], 11)
                            ^ gmul(a[(row + 2) % 4], 13)
                            ^ gmul(a[(row + 3) % 4], 9);
                    }
                }
            }
            *s = t;
        }
    }
}

/// Pure AES ECB/CBC with optional PKCS7. Returns the output or a CC status.
fn crypt(
    encrypt: bool,
    options: u32,
    key: &[u8],
    iv: Option<[u8; 16]>,
    input: &[u8],
) -> Result<Vec<u8>, i32> {
    let aes = Aes::new(key).ok_or(K_CC_PARAM_ERROR)?;
    let pkcs7 = options & K_CC_OPTION_PKCS7 != 0;
    let ecb = options & K_CC_OPTION_ECB != 0;
    let mut data = input.to_vec();
    if encrypt && pkcs7 {
        let pad = 16 - data.len() % 16;
        data.extend(std::iter::repeat(pad as u8).take(pad));
    }
    if data.len() % 16 != 0 {
        return Err(K_CC_PARAM_ERROR);
    }
    let mut chain = iv.unwrap_or([0; 16]);
    for block in data.chunks_mut(16) {
        let mut b: [u8; 16] = block.try_into().unwrap();
        if encrypt {
            if !ecb {
                b.iter_mut().zip(&chain).for_each(|(x, c)| *x ^= c);
            }
            aes.encrypt(&mut b);
            chain = b;
        } else {
            let cipher = b;
            aes.decrypt(&mut b);
            if !ecb {
                b.iter_mut().zip(&chain).for_each(|(x, c)| *x ^= c);
            }
            chain = cipher;
        }
        block.copy_from_slice(&b);
    }
    if !encrypt && pkcs7 {
        let pad = *data.last().ok_or(K_CC_DECODE_ERROR)? as usize;
        if pad == 0
            || pad > 16
            || pad > data.len()
            || !data[data.len() - pad..].iter().all(|&b| b as usize == pad)
        {
            return Err(K_CC_DECODE_ERROR);
        }
        data.truncate(data.len() - pad);
    }
    Ok(data)
}

/// `CCCrypt(op, alg, options, key, keyLength, iv, dataIn, dataInLength,
/// dataOut, dataOutAvailable, dataOutMoved)`: 11 args, more than the
/// generic ABI glue handles, so they're read off the stack here.
pub fn CCCrypt(env: &mut Environment) -> i32 {
    let regs = *env.cpu.regs();
    let sp: ConstPtr<u32> = Ptr::from_bits(regs[Cpu::SP]);
    let arg = |env: &Environment, i: usize| -> u32 {
        if i < 4 {
            regs[i]
        } else {
            env.mem.read(sp + (i - 4) as GuestUSize)
        }
    };
    let (op, alg, options) = (arg(env, 0), arg(env, 1), arg(env, 2));
    let (key, key_len, iv) = (arg(env, 3), arg(env, 4), arg(env, 5));
    let (data_in, data_in_len) = (arg(env, 6), arg(env, 7));
    let (data_out, data_out_avail, data_out_moved) = (arg(env, 8), arg(env, 9), arg(env, 10));
    if alg != 0 {
        log!("CCCrypt: unsupported algorithm {alg}");
        return K_CC_UNIMPLEMENTED;
    }
    let key = env
        .mem
        .bytes_at(ConstPtr::<u8>::from_bits(key), key_len)
        .to_vec();
    let iv = (iv != 0).then(|| {
        env.mem
            .bytes_at(ConstPtr::<u8>::from_bits(iv), 16)
            .try_into()
            .unwrap()
    });
    let input = env
        .mem
        .bytes_at(ConstPtr::<u8>::from_bits(data_in), data_in_len)
        .to_vec();
    let out = match crypt(op == 0, options, &key, iv, &input) {
        Ok(out) => out,
        Err(status) => return status,
    };
    let moved: MutPtr<GuestUSize> = Ptr::from_bits(data_out_moved);
    if !moved.is_null() {
        env.mem.write(moved, out.len() as GuestUSize);
    }
    if out.len() as u32 > data_out_avail {
        return K_CC_BUFFER_TOO_SMALL;
    }
    env.mem
        .bytes_at_mut(MutPtr::<u8>::from_bits(data_out), out.len() as GuestUSize)
        .copy_from_slice(&out);
    K_CC_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn fips197_vectors() {
        let pt = hex("00112233445566778899aabbccddeeff");
        for (key, ct) in [
            (
                "000102030405060708090a0b0c0d0e0f",
                "69c4e0d86a7b0430d8cdb78070b4c55a",
            ),
            (
                "000102030405060708090a0b0c0d0e0f1011121314151617",
                "dda97ca4864cdfe06eaf70a0ec0d7191",
            ),
            (
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
                "8ea2b7ca516745bfeafc49904b496089",
            ),
        ] {
            let out = crypt(true, K_CC_OPTION_ECB, &hex(key), None, &pt).unwrap();
            assert_eq!(out, hex(ct));
            assert_eq!(
                crypt(false, K_CC_OPTION_ECB, &hex(key), None, &out).unwrap(),
                pt
            );
        }
    }

    #[test]
    fn cbc_pkcs7_round_trip() {
        let key = [7u8; 32];
        let msg = b"level=11;coins=250";
        let ct = crypt(true, K_CC_OPTION_PKCS7, &key, None, msg).unwrap();
        assert_eq!(ct.len(), 32);
        assert_eq!(
            crypt(false, K_CC_OPTION_PKCS7, &key, None, &ct).unwrap(),
            msg
        );
    }
}
