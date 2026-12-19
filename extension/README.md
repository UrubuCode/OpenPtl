# A extensão

TypeScript, empacotado com o Bun. Não há npm nem bundler de configuração:
`build.ts` é o build inteiro.

```bash
bun install
bun run build      # escreve dist/
bun run typecheck  # tsc --noEmit
```

Carregue `extension/dist` como extensão sem empacotar.

## Onde fica o quê

| pasta | o que é |
| --- | --- |
| `src/manifest.ts` | o manifesto como dados, com o motivo de cada permissão ao lado |
| `src/link/` | o canal cifrado com o aplicativo. O par é `src/libs/browser_channel.rs` |
| `src/api/` | os pedidos ao cofre, nos termos das telas |
| `src/background/` | o service worker: atalhos, menu, área de transferência, scripts nas páginas |
| `src/content/` | o que roda dentro das páginas: detecção, ícone no campo, oferta de salvar, chaves de acesso |
| `src/ui/` | a janela da extensão |
| `public/` | HTML, CSS e ícones, copiados para `dist` sem passar pelo bundler |

## As permissões, e por que cada uma

Está tudo em `src/manifest.ts`, junto do código. O resumo:

`nativeMessaging` é a ponte com o aplicativo — sem ela não há cofre.
`storage` guarda a chave de pareamento e as preferências, nunca um segredo.
`activeTab` é a página que a pessoa está olhando, quando ela pede para
preencher. `scripting` injeta o preenchimento. `contextMenus` e `alarms`
são o menu do botão direito e o prazo que apaga a senha copiada.
`offscreen` existe porque um service worker não tem DOM e
`navigator.clipboard` precisa de um. `clipboardWrite` e `clipboardRead`
escrevem a senha e a leem de volta antes de apagar — ler antes é o que
impede apagar algo que a pessoa copiou depois.

**O acesso às páginas é opcional**, pedido em tempo de execução a partir de
um clique. Como permissão obrigatória, o navegador exige "ler e alterar
todos os seus dados em todos os sites" antes de a pessoa ter visto a
extensão fazer qualquer coisa. Sem ele, a janela ainda lista e copia; só o
que aparece dentro das páginas fica de fora.

## O canal

`src/link/` tem de andar junto de `src/libs/browser_channel.rs`: os
rótulos, a **ordem** dos quatro cruzamentos ECDH e os contadores. Divergir
num byte não dá erro legível — os dois lados simplesmente deixam de se
entender.

A identidade da extensão é a chave pública, guardada no IndexedDB e gerada
como não exportável: o navegador a usa e não a entrega nem ao nosso código.
O pareamento prova **continuidade** — "é a mesma parte que você pareou" —,
que é o máximo que um canal local permite provar.

## Páginas de teste

`teste/` tem formulários para experimentar a detecção sem depender de um
site de verdade.
