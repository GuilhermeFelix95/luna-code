//! Som embutido da Luna (P13): dois tons curtos gerados em código (base: `spikes/notify`, `amostras`).
//! A geração é pura e testada em qualquer SO. A reprodução (rodio) só existe no Windows.

use std::f32::consts::PI;

pub const TAXA_HZ: u32 = 44_100;
const DURACAO_S: f32 = 0.35;
const PICO: f32 = 0.3;
const ATAQUE_S: f32 = 0.010;

/// Amostras mono: tom de 880 Hz (0 a 0,20 s) e de 1320 Hz (0,15 a 0,35 s), pico 0,3,
/// ataque de 10 ms e queda linear até o fim de cada tom.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn gera_amostras() -> Vec<f32> {
    let taxa = TAXA_HZ as f32;
    let n = (taxa * DURACAO_S) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / taxa;
            let a = envelope(t, 0.0, 0.20) * (2.0 * PI * 880.0 * t).sin();
            let b = envelope(t, 0.15, 0.35) * (2.0 * PI * 1320.0 * t).sin();
            PICO * (a + b) / 2.0
        })
        .collect()
}

/// Ataque linear de `ATAQUE_S` e queda linear até `fim`; zero fora de `[inicio, fim)`.
fn envelope(t: f32, inicio: f32, fim: f32) -> f32 {
    if t < inicio || t >= fim {
        return 0.0;
    }
    let u = t - inicio;
    let ataque = (u / ATAQUE_S).min(1.0);
    let queda = ((fim - t) / (fim - inicio)).clamp(0.0, 1.0);
    ataque * queda
}

/// Toca o som em thread própria. Erros (sem dispositivo, por exemplo) só vão ao log.
#[cfg(windows)]
pub fn toca() {
    std::thread::spawn(|| {
        if let Err(e) = reproduz() {
            eprintln!("notificacao: som da Luna nao tocou: {e}");
        }
    });
}

#[cfg(windows)]
fn reproduz() -> Result<(), Box<dyn std::error::Error>> {
    use rodio::buffer::SamplesBuffer;
    use rodio::{DeviceSinkBuilder, Player};
    use std::num::NonZero;

    const CANAIS: NonZero<u16> = NonZero::new(1).unwrap();
    const TAXA: NonZero<u32> = NonZero::new(TAXA_HZ).unwrap();

    let mut sink = DeviceSinkBuilder::open_default_sink()?;
    sink.log_on_drop(false);
    let player = Player::connect_new(sink.mixer());
    player.append(SamplesBuffer::new(CANAIS, TAXA, gera_amostras()));
    player.sleep_until_end();
    Ok(())
}

/// Fora do Windows não há som: a chamada não faz nada.
#[cfg(not(windows))]
pub fn toca() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dura_cerca_de_350_ms() {
        let amostras = gera_amostras();
        let segundos = amostras.len() as f32 / TAXA_HZ as f32;
        assert!((segundos - 0.35).abs() < 0.001, "duracao {segundos} s");
    }

    #[test]
    fn amostras_sao_finitas_e_respeitam_o_pico() {
        let amostras = gera_amostras();
        assert!(amostras.iter().all(|x| x.is_finite()), "NaN ou infinito no buffer");
        let pico = amostras.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
        assert!(pico <= PICO + 1e-6, "pico {pico} acima de {PICO}");
        assert!(pico > 0.1, "buffer praticamente mudo (pico {pico})");
    }

    #[test]
    fn comeca_e_termina_perto_de_zero_sem_clique() {
        let amostras = gera_amostras();
        assert!(amostras.first().is_some_and(|x| x.abs() < 1e-6));
        assert!(amostras.last().is_some_and(|x| x.abs() < 0.01));
    }

    #[test]
    fn envelope_tem_ataque_e_queda() {
        // Ataque: metade do caminho em 5 ms (0,5 do ataque x 0,975 da queda).
        assert!((envelope(0.005, 0.0, 0.20) - 0.4875).abs() < 1e-4);
        // Pleno ao fim do ataque e queda linear até o fim do tom.
        assert!((envelope(0.010, 0.0, 0.20) - 0.95).abs() < 1e-4);
        assert!((envelope(0.100, 0.0, 0.20) - 0.5).abs() < 1e-4);
        // Fora do intervalo do tom: silêncio.
        assert_eq!(envelope(0.25, 0.0, 0.20), 0.0);
        assert_eq!(envelope(-0.01, 0.0, 0.20), 0.0);
    }
}
