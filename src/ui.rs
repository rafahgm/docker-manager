//! Tela de verificação da Fase 0.
//!
//! Exercita as três coisas que o resto do app depende: WinUI 3 via reactor,
//! Direct2D via `windows-canvas`, e a ponte thread de trabalho → thread de UI
//! (`use_async_state`, que marshala a escrita de estado de volta para a STA).
//! O probe é um connect TCP puro em `std::net` — o cliente Docker de verdade
//! (bollard) chega na Fase 1.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use windows_canvas::*;
use windows_reactor::*;

/// Docker no WSL exposto por TCP pelo próprio usuário (ver README).
const DEFAULT_ENDPOINT: &str = "tcp://localhost:2375";

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, PartialEq)]
enum Probe {
    Idle,
    Running,
    Ok(String),
    Fail(String),
}

impl Probe {
    /// Código lido pelo canvas para escolher a cor do pulso.
    fn code(&self) -> u8 {
        match self {
            Probe::Idle => 0,
            Probe::Running => 1,
            Probe::Ok(_) => 2,
            Probe::Fail(_) => 3,
        }
    }

    fn message(&self) -> String {
        match self {
            Probe::Idle => "Nenhum teste executado ainda.".to_string(),
            Probe::Running => "Testando…".to_string(),
            Probe::Ok(addr) => format!("Porta aberta em {addr} — o daemon responde no TCP."),
            Probe::Fail(err) => format!("Sem resposta: {err}"),
        }
    }
}

pub fn home(cx: &mut RenderCx) -> Element {
    let (endpoint, set_endpoint) = cx.use_state(DEFAULT_ENDPOINT.to_string());
    let (probe, set_probe) = cx.use_async_state(Probe::Idle);

    // Espelhos lidos de dentro do loop de desenho.
    let frame = cx.use_ref(0_u64);
    let status = cx.use_ref(0_u8);
    status.set(probe.code());

    let on_test = {
        let set_probe = set_probe.clone();
        let endpoint = endpoint.clone();
        move || {
            set_probe.call(Probe::Running);
            let set_probe = set_probe.clone();
            let endpoint = endpoint.clone();
            // Trabalho fora da thread de UI; o resultado volta pelo marshaller.
            std::thread::spawn(move || {
                set_probe.call(match probe_endpoint(&endpoint) {
                    Ok(addr) => Probe::Ok(addr),
                    Err(err) => Probe::Fail(err),
                });
            });
        }
    };

    let pad = Thickness::uniform(24.0);

    grid((
        Element::from(
            vstack((
                title("Docker Manager"),
                caption("Nativo para Windows — WinUI 3 + Direct2D, sem WebView."),
            ))
            .spacing(4.0)
            .margin(pad),
        )
        .grid_row(0),
        pulse_canvas(frame, status)
            .margin(Thickness {
                left: 24.0,
                top: 0.0,
                right: 24.0,
                bottom: 0.0,
            })
            .grid_row(1),
        Element::from(
            vstack((
                text_block("Endpoint do daemon").bold(),
                hstack((
                    Element::from(text_box(endpoint).on_text_changed(set_endpoint)).width(320.0),
                    button("Testar conexão").on_click(on_test).accent(),
                ))
                .spacing(8.0),
                caption(probe.message()).wrap(),
            ))
            .spacing(8.0)
            .margin(pad),
        )
        .grid_row(2),
    ))
    .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
    .into()
}

/// Pulso animado — valida o pipeline Direct2D/DirectWrite ponta a ponta.
fn pulse_canvas(frame: HookRef<u64>, status: HookRef<u8>) -> Element {
    animated_canvas(move |ctx| {
        *frame.borrow_mut() += 1;
        let t = *frame.borrow() as f32 * 0.03;

        let color = match *status.borrow() {
            1 => ColorF::new(0.95, 0.72, 0.20, 1.0), // testando
            2 => ColorF::new(0.30, 0.78, 0.45, 1.0), // ok
            3 => ColorF::new(0.90, 0.35, 0.35, 1.0), // falhou
            _ => ColorF::CORNFLOWER_BLUE,
        };

        ctx.clear(ColorF::TRANSPARENT);

        let center = Vector2::new(ctx.width / 2.0, ctx.height / 2.0);
        let base = ctx.width.min(ctx.height) * 0.18;

        let Ok(brush) = ctx.create_solid_brush(color) else {
            return;
        };

        // Três anéis defasados, esmaecendo conforme expandem.
        for i in 0..3 {
            let phase = (t + i as f32 * 0.6) % 3.0 / 3.0;
            brush.set_color(ColorF::new(color.r, color.g, color.b, 0.35 * (1.0 - phase)));
            ctx.fill_ellipse(
                &Ellipse::circle(center, base * (0.6 + phase * 1.4)),
                &brush,
            );
        }

        brush.set_color(color);
        ctx.fill_ellipse(&Ellipse::circle(center, base * 0.5), &brush);
    })
    .into()
}

/// `tcp://host:porta` (ou `host:porta`) → connect TCP com timeout.
fn probe_endpoint(endpoint: &str) -> std::result::Result<String, String> {
    let authority = endpoint
        .trim()
        .trim_start_matches("tcp://")
        .trim_start_matches("http://")
        .trim_end_matches('/');

    if authority.is_empty() {
        return Err("endpoint vazio".to_string());
    }

    let target = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:2375")
    };

    let addr = target
        .to_socket_addrs()
        .map_err(|e| format!("não resolveu {target}: {e}"))?
        .next()
        .ok_or_else(|| format!("nenhum endereço para {target}"))?;

    TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| e.to_string())?;
    Ok(addr.to_string())
}
