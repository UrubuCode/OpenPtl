import { codeOf, oldPasswords, secretOf } from "./requests.js";
import { $, copyPassword, copyUser, emptyRow, icon, paintPassword, passwordRow, show } from "./ui.js";

const HIDDEN = "••••••••••••";
let ticking;

/** Código 2FA com a contagem. Pede outro ao OpenPtl quando vence. */
async function showCode(origin, login, guard) {
  clearInterval(ticking);
  const { codigo, restam } = await codeOf(origin, login.id);
  // A tela pode ter fechado enquanto o pedido ia e voltava.
  if ($("detail").hidden) return;
  const half = codigo.length / 2;
  $("detail-code").textContent = `${codigo.slice(0, half)} ${codigo.slice(half)}`;
  $("detail-copy-code").onclick = guard(() => copyPassword(codigo, "Código copiado"));
  const end = Date.now() + restam * 1000;
  const tick = () => {
    const left = Math.ceil((end - Date.now()) / 1000);
    $("detail-left").textContent = `${Math.max(0, left)} s`;
    if (left <= 0) showCode(origin, login, guard).catch(() => clearInterval(ticking));
  };
  ticking = setInterval(tick, 500);
  tick();
}

/**
 * Tela de um login. A senha só é pedida ao OpenPtl ao revelar ou copiar, e
 * não fica guardada em variável: ocultar apaga da tela.
 */
export function openDetail(origin, login, { fill, edit, guard }) {
  const reveal = $("reveal");
  const password = async () => (await secretOf(origin, login.id)).senha;

  const label = (text, name) => {
    icon(reveal, name);
    reveal.title = text;
    reveal.setAttribute("aria-label", text);
  };
  const hide = () => {
    $("detail-password").textContent = HIDDEN;
    reveal.dataset.shown = "";
    label("Mostrar senha", "eye");
  };
  hide();
  $("detail-user").textContent = login.usuario;
  $("detail-site").textContent = new URL(origin).host;

  reveal.onclick = guard(async () => {
    if (reveal.dataset.shown) return hide();
    paintPassword($("detail-password"), await password());
    reveal.dataset.shown = "1";
    label("Ocultar senha", "eye-off");
  });
  $("detail-copy-user").onclick = guard(() => copyUser(login.usuario));
  $("detail-copy-password").onclick = guard(async () => copyPassword(await password()));
  $("detail-fill").onclick = guard(fill);
  $("detail-edit").onclick = guard(async () => {
    close();
    await edit();
  });

  $("detail-old").onclick = guard(async () => {
    const passwords = await oldPasswords(origin, login.id);
    $("detail-old").hidden = true;
    $("detail-old-list").hidden = false;
    const rows = passwords.map(({ senha, ate }) =>
      passwordRow(`até ${new Date(ate * 1000).toLocaleDateString("pt-BR")}`, senha),
    );
    $("detail-old-list").replaceChildren(...(rows.length ? rows : [emptyRow("Nenhuma troca de senha até agora.")]));
  });
  $("detail-old").hidden = false;
  $("detail-old-list").hidden = true;

  const close = () => {
    clearInterval(ticking);
    $("detail-old-list").replaceChildren();
    hide();
    $("detail-code").textContent = "";
    show("vault");
  };
  show("detail", { title: login.titulo, back: close });

  $("detail-code-row").hidden = !login.tem_codigo;
  if (login.tem_codigo) {
    guard(() => showCode(origin, login, guard))({ currentTarget: $("detail-copy-code") });
  }
}
