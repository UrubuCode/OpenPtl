//! Mede o custo real do Argon2id do cofre.
//!
//! O número importa: é o tempo que o usuário espera a cada desbloqueio, e o
//! que o atacante paga por tentativa de dicionário.

use std::time::Instant;

use argon2::{Algorithm, Argon2, Params, Version};

fn main() {
    let profiles = [
        ("anterior (OWASP minimo)", 19_456u32, 3u32),
        ("v1 piso aceito", 64 * 1024, 3),
        ("v1 recomendado", 256 * 1024, 3),
    ];

    for (label, m_cost, t_cost) in profiles {
        let params = Params::new(m_cost, t_cost, 1, Some(32)).expect("params");
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

        let mut key = [0u8; 32];
        let start = Instant::now();
        argon
            .hash_password_into(b"uma-senha-mestre-longa", &[7u8; 16], &mut key)
            .expect("kdf");
        let elapsed = start.elapsed();

        println!(
            "{:<26} m={:>7} KiB  t={}  ->  {:>7.0} ms",
            label,
            m_cost,
            t_cost,
            elapsed.as_secs_f64() * 1000.0
        );
    }
}
