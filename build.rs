// Deploy self-contained: baixa o runtime do Windows App SDK (nuget) e o copia
// para junto do .exe, além de embutir o app.manifest. O app roda sem exigir o
// runtime instalado na máquina — e sem chamar `bootstrap()` no main.
// Requer rede na primeira compilação.
fn main() {
    windows_reactor_setup::as_self_contained();
}
