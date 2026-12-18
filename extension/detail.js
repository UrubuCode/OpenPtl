import { codeOf, oldPasswords } from "./requests.js";
import { $, copyPassword, copyUser, emptyRow, icon, paintPassword, passwordRow, show } from "./ui.js";

const HIDDEN = "••••••••••••";
let ticking;

function paintCode(codigo) {
  const half = codigo.length / 2;
  $("detail-code").textContent = `${codigo.slice(0, half)} ${codigo.slice(half)}`;
}

/** Código 2FA com a contagem. Pede outro ao OpenPtl quando vence. */
async function showCode(login, { origin, guard }) {
  clearInterval(ticking);
  const { codigo, restam } = await codeOf(origin, login.id);
  // A tela pode ter fechado enquanto o pedido ia e voltava.
  if ($("detail").hidden) return;
  paintCode(codigo);
  $("detail-copy-code").onclick = guard(() => copyPassword(codigo, "Código copiado"));
  const end = Date.now() + restam * 1000;
  const tick = () => {
    const left = Math.ceil((end - Date.now()) / 1000);
    $("detail-left").textContent = `${Math.max(0, left)} s`;
    if (left <= 0) showCode(login, { origin, guard }).catch(() => clearInterval(ticking));
  };
  ticking = setInterval(tick, 500);
  tick();
}

/**
 * Tela de um login. A senha só é pedida ao OpenPtl ao revelar ou copiar, e
 * não fica guardada em variável: ocultar apaga da tela.
 */
export function openDetail(login, actions) {
  const { here, origin, guard } = actions;
  const reveal = $("reveal");

  const label = (button, text, name) => {
    icon(button, name);
    button.title = text;
    button.setAttribute("aria-label", text);
  };
  const hide = () => {
    $("detail-password").textContent = HIDDEN;
    reveal.dataset.shown = "";
    label(reveal, "Mostrar senha", "eye");
  };
  const close = () => {
    clearInterval(ticking);
    hide();
    $("detail-old-list").replaceChildren();
    $("detail-code").textContent = "";
    $("detail-left").textContent = "";
    show("vault");
  };

  hide();
  $("detail-user").textContent = login.usuario;
  $("detail-site").textContent = login.sites.map((site) => site.replace(/^https:\/\//, "")).join(", ") || "Nenhum";
  label($("detail-star"), login.favorito ? "Tirar dos favoritos" : "Marcar como favorito", "star");
  $("detail-star").dataset.on = login.favorito ? "1" : "";

  reveal.onclick = guard(async () => {
    if (reveal.dataset.shown) return hide();
    paintPassword($("detail-password"), (await actions.secret()).senha);
    reveal.dataset.shown = "1";
    label(reveal, "Ocultar senha", "eye-off");
  });
  $("detail-star").onclick = guard(async () => {
    await actions.favorite();
    close();
  });
  $("detail-copy-user").onclick = guard(() => copyUser(login.usuario));
  $("detail-copy-password").onclick = guard(async () => copyPassword((await actions.secret()).senha));
  $("detail-fill").onclick = guard(actions.fill);
  $("detail-open").onclick = guard(actions.open);
  $("detail-edit").onclick = guard(async () => {
    close();
    await actions.edit();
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

  // De outro site: nada de preencher aqui, e editar é no aplicativo.
  $("detail-fill").hidden = $("detail-edit").hidden = $("detail-old").hidden = !here;
  $("detail-open").hidden = here || !login.sites.length;
  $("detail-other").hidden = here;
  $("detail-old-list").hidden = true;
  show("detail", { title: login.titulo, back: close });

  $("detail-code-row").hidden = !login.tem_codigo;
  if (!login.tem_codigo) return;
  if (here) {
    guard(() => showCode(login, actions))({ currentTarget: $("detail-copy-code") });
  } else {
    $("detail-code").textContent = "••• •••";
    $("detail-copy-code").onclick = guard(async () => {
      const { codigo } = (await actions.secret()).codigo;
      paintCode(codigo);
      await copyPassword(codigo, "Código copiado");
    });
  }
}
