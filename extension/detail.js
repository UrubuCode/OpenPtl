import { ask } from "./api.js";
import { $, copyPassword, copyText, icon, paintPassword, show } from "./ui.js";

const HIDDEN = "••••••••••••";

/**
 * Tela de um login. A senha só é pedida ao OpenPtl ao revelar ou copiar, e
 * não fica guardada em variável: ocultar apaga da tela.
 */
export function openDetail(origin, login, { fill, guard }) {
  const reveal = $("reveal");
  const password = async () => (await ask("segredo", { origem: origin, item: login.id })).senha;

  const hide = () => {
    $("detail-password").textContent = HIDDEN;
    icon(reveal, "eye");
    reveal.title = "Mostrar senha";
    reveal.setAttribute("aria-label", reveal.title);
    reveal.dataset.shown = "";
  };
  hide();
  $("detail-user").textContent = login.usuario;
  $("detail-site").textContent = new URL(origin).host;

  reveal.onclick = guard(async () => {
    if (reveal.dataset.shown) return hide();
    paintPassword($("detail-password"), await password());
    icon(reveal, "eye-off");
    reveal.title = "Ocultar senha";
    reveal.setAttribute("aria-label", reveal.title);
    reveal.dataset.shown = "1";
  });
  $("detail-copy-user").onclick = guard(() => copyText(login.usuario, "Usuário copiado."));
  $("detail-copy-password").onclick = guard(async () => copyPassword(await password()));
  $("detail-fill").onclick = guard(fill);

  show("detail", {
    title: login.titulo,
    back: () => {
      hide();
      show("vault");
    },
  });
}
