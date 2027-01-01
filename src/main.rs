//! The desktop binary. The code lives in the library beside it (`lib.rs`),
//! which is also what an Android build compiles — a binary cannot be the
//! `cdylib` that Android needs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    // A IA inicia o próprio executável como ponte; a release é um arquivo só.
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|argument| argument == "mcp") {
        // `--token <codigo>`: a matrícula, apresentada uma vez. Um
        // argumento desconhecido PARA a ponte em vez de ser ignorado --
        // quem escreveu `--vault trabalho` achando que escolheu o cofre
        // precisa descobrir agora, e não depois de usar o cofre errado
        // sem nenhum sinal.
        let mut token = None;
        let mut rest = arguments;
        while let Some(argument) = rest.next() {
            match argument.to_str() {
                Some("--token") => {
                    token = rest.next().and_then(|value| value.into_string().ok());
                    if token.is_none() {
                        anyhow::bail!("--token needs the code that follows it");
                    }
                }
                other => anyhow::bail!(
                    "openptl mcp does not understand {}. It takes --token <code>.",
                    other.unwrap_or("that argument"),
                ),
            }
        }
        return openptl::run_bridge(token);
    }
    openptl::run_window()
}
