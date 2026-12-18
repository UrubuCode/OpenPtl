# Extensão: o que o Bitwarden tem e a nossa não

> Primeiro levantamento, com erros. Vale o estudo em
> `2026-12-18-estudo-bitwarden.md`, que o corrige e traz a ordem atual.

Levantamento feito lendo o código de `bitwarden/clients` (b02a5f7): manifesto,
atalhos, menu de contexto, telas de ajustes, formulário de item e os módulos de
preenchimento. Só estudo; nada foi copiado. Não rodamos a extensão deles.

Já temos: logins do site aberto, preencher, copiar, detalhes, gerador, limpeza
da senha copiada, temas, destravar com senha ou Ledger, ícone nos campos (abre
a janela), Firefox e Chrome.

## 1. Uso diário

| Função | Como é lá | O que exige aqui |
| --- | --- | --- |
| Criar, editar e excluir login | formulário na extensão, com gerador embutido e "salvar e preencher" | pedidos novos no canal |
| Perguntar se salva ou atualiza a senha | aviso na página depois de entrar; lista de sites ignorados | script em todos os sites (mesma permissão do ícone) |
| Lista colada no campo | sugestões e "novo login" sem abrir a janela | página da extensão num quadro isolado |
| Ver e buscar o cofre inteiro | busca, filtros, favoritos | **decisão**: hoje a extensão só recebe o site aberto |
| Código 2FA | mostra com contagem, copia sozinho ao preencher | cálculo no app; o campo `totp` já existe no cofre |
| Número de logins no ícone da barra | opcional | permissão de todos os sites |
| Atalhos de teclado | preencher, gerar senha, trancar, abrir | só manifesto e fundo |
| Menu do botão direito | preencher, copiar usuário, senha e 2FA, gerar senha | permissão `contextMenus` |
| Trancar pela extensão | botão e atalho | pedido novo no canal |

## 2. Completar

- Login em duas etapas, iframe, shadow DOM e formulário montado depois.
- Gerador: frase-senha, nome de usuário, mínimos de números e símbolos, histórico.
- Campos personalizados, histórico de senhas, lixeira, pastas, anexos.
- Regra por endereço no próprio item; domínios bloqueados.
- Importar de outros gerenciadores e exportar.
- Janela separada ou painel lateral; largura e modo compacto; ícones dos sites.

## 3. Maior

- Chaves de acesso (passkeys).
- Cartões, identidades, documentos e chaves SSH como itens. Notas e chaves SSH
  já existem no cofre do OpenPtl; falta mostrá-las.
- Destravar com PIN ou biometria do sistema.
- Aviso de senha fraca, repetida ou vazada.
- Login na janela do próprio navegador (autenticação HTTP).

## Fora

Organizações, coleções, Send, acesso de emergência, dispositivos e planos pagos
dependem do servidor deles. Preencher ao carregar a página fica fora por
segurança: lá mesmo é desligado por padrão e vem com aviso.

## Ordem proposta

1. Criar, editar e excluir; trancar; atalhos; menu do botão direito; 2FA.
2. Perguntar se salva ou atualiza; lista colada no campo; número no ícone.
3. Cofre inteiro com busca e favoritos, conforme a decisão.
4. Detecção de formulários mais ampla, testada em sites reais.
5. Chaves de acesso.

## Situação em 2026-12-18

Feito: senhas anteriores e lixeira; rascunho e ação retomada ao destrancar;
detecção em duas etapas, componentes e 2FA; cofre inteiro com busca e
favoritos; salvar e atualizar; lista no campo, senha nova em cadastro e número
no ícone; chaves de acesso (ES256).

Falta:

- Chaves de acesso: pedidos dentro de quadros, origens relacionadas
  (`/.well-known/webauthn`), verificar com o Ledger, importar e exportar.
- Cartões, identidades, notas e chaves SSH na extensão.
- Importar de outros gerenciadores; desligar o gerenciador do navegador.
- Instalador levar a ponte e canal ligado fora do desenvolvimento.
- Revisão externa do protocolo do canal.
- Ensaio em sites reais, no Edge, no Linux e no macOS.
