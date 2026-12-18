// Reconhece os campos de login de um quadro e escreve neles.
//
// Roda dentro da página, no mundo isolado da extensão: a página não vê nem
// chama nada daqui. Script comum, e não módulo, porque é injetado. Usado pelo
// preenchimento e pelo ícone nos campos, para os dois nunca discordarem.

globalThis.openptlForms ??= (() => {
  const api = globalThis.browser ?? globalThis.chrome;

  // Português e inglês, sem acento: `hints` já os tira.
  const USER = /user|login|e-?mail|usuario|account|conta\b|cpf|cnpj|matricula|identif|phone|telefone|celular/;
  const SEARCH = /search|busca|pesquis|query|\bq\b/;
  const NEWSLETTER = /newsletter|subscri|assin(e|ar|atura)|novidades/;
  const NEW_PASSWORD = /\bnew|nova|novo|confirm|repe(at|tir|ta)|again|retype|verify|create|crie|criar|cadastr|regist|sign-?up/;
  const CONFIRM = /confirm|repe(at|tir|ta)|again|retype|verify/;
  const CODE = /\botp|one-?time|totp|2fa|mfa|two-?factor|verification|verificacao|authenticat|auth-?code|security-?code|codigo|\btoken|\bpin\b/;
  const CODE_TYPES = ["text", "tel", "number", "password"];

  function shadowOf(element) {
    // O primeiro é do Firefox; o segundo, do Chrome. Alcançam até o fechado.
    return element.openOrClosedShadowRoot ?? api.dom?.openOrClosedShadowRoot?.(element) ?? element.shadowRoot;
  }

  /** Todos os `input`, inclusive dentro de componentes, na ordem da página. */
  function allInputs(root = document, found = []) {
    for (const element of root.querySelectorAll("*")) {
      if (element.localName === "input") found.push(element);
      // Só elemento com hífen no nome, e mais alguns, pode ter shadow root.
      else if (element.localName.includes("-") || ["div", "span", "section", "main"].includes(element.localName)) {
        const shadow = shadowOf(element);
        if (shadow) allInputs(shadow, found);
      }
    }
    return found;
  }

  function usable(field) {
    if (field.disabled || field.readOnly) return false;
    const box = field.getBoundingClientRect();
    return (
      box.width > 8 &&
      box.height > 8 &&
      field.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    );
  }

  const plain = (text) =>
    text
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      // `novaSenha` e `nova_senha` viram palavras separadas.
      .replace(/([a-z])([A-Z])/g, "$1 $2")
      .replace(/_/g, " ")
      .toLowerCase();

  const ownHints = (element) =>
    ["name", "id", "placeholder", "aria-label", "title", "data-testid"]
      .map((name) => element?.getAttribute?.(name) ?? "")
      .join(" ");

  function hints(field) {
    const labels = [...(field.labels ?? [])].map((label) => label.textContent.slice(0, 80));
    return plain(`${ownHints(field)} ${labels.join(" ")}`);
  }

  const auto = (field) => field.autocomplete.toLowerCase().split(/\s+/);
  const isText = (field) => ["text", "email", "tel", "url"].includes(field.type);
  const isSearch = (field) => field.type === "search" || field.role === "searchbox" || SEARCH.test(hints(field));
  const up = (node) => node.parentNode ?? node.host ?? null;

  function contains(box, node) {
    for (let at = node; at; at = up(at)) if (at === box) return true;
    return false;
  }

  /** Campos de texto que podem ser o usuário desta senha. */
  function candidates(password, fields) {
    const before = fields
      .slice(0, fields.indexOf(password))
      .filter((field) => isText(field) && !isSearch(field) && !auto(field).includes("one-time-code"));
    if (password.form) return before.filter((field) => field.form === password.form);
    // Sem `<form>`: o menor bloco em volta da senha que tenha algum. Assim a
    // busca do cabeçalho não entra quando a etapa só tem a senha.
    const limit = document.body;
    for (let box = up(password), steps = 0; box && box !== limit && steps < 8; box = up(box), steps++) {
      const inside = before.filter((field) => contains(box, field));
      if (inside.length) return inside;
    }
    return [];
  }

  function userFor(password, fields) {
    const found = candidates(password, fields);
    return (
      found.find((field) => auto(field).includes("username")) ??
      found.findLast((field) => auto(field).includes("email") || USER.test(hints(field)) || field.type === "email") ??
      found.at(-1) ??
      null
    );
  }

  function codeFields(fields) {
    const marked = fields.filter((field) => auto(field).includes("one-time-code"));
    // Um quadrinho por algarismo.
    const boxes = fields.filter((field) => field.maxLength === 1 && CODE_TYPES.includes(field.type));
    if (boxes.length >= 6 && boxes.length <= 8) return boxes;
    if (marked.length) return marked.slice(0, 1);
    const named = fields.filter(
      (field) => CODE_TYPES.includes(field.type) && CODE.test(hints(field)) && !USER.test(hints(field)) && !isSearch(field),
    );
    return named.length === 1 ? named : [];
  }

  /** Primeira etapa de um login em duas: só o usuário, sem senha à vista. */
  function loneUser(fields) {
    const marked = fields.find((field) => auto(field).includes("username"));
    if (marked) return marked;
    const texts = fields.filter((field) => isText(field) && !isSearch(field));
    if (texts.length !== 1 || !(USER.test(hints(texts[0])) || texts[0].type === "email")) return null;
    const form = texts[0].form;
    const around = plain(`${ownHints(form)} ${form?.getAttribute("action") ?? ""} ${hints(texts[0])} ${form?.textContent.slice(0, 300) ?? ""}`);
    return NEWSLETTER.test(around) ? null : texts[0];
  }

  /**
   * O que este quadro tem:
   * - `login`: `password`, e `user` se houver;
   * - `usuario`: só `user`, primeira etapa;
   * - `codigo`: `code`, um campo ou um por algarismo;
   * - `cadastro`: `fresh`, as senhas novas, e `user`;
   * - `troca`: `password` é a atual e `fresh` as novas.
   */
  function find() {
    const fields = allInputs().filter(usable);
    const passwords = fields.filter((field) => field.type === "password");
    const code = codeFields(fields);
    if (code.length && (!passwords.length || passwords.every((field) => code.includes(field)))) {
      return { kind: "codigo", code };
    }
    if (!passwords.length) {
      const user = loneUser(fields);
      return user ? { kind: "usuario", user } : { kind: null };
    }

    const current = passwords.find((field) => auto(field).includes("current-password"));
    let fresh = passwords.filter((field) => auto(field).includes("new-password"));
    if (!fresh.length) fresh = passwords.filter((field) => field !== current && NEW_PASSWORD.test(hints(field)));
    // Quem vem logo antes de "confirme a senha" também é senha nova.
    for (const field of [...fresh]) {
      const before = passwords[passwords.indexOf(field) - 1];
      if (CONFIRM.test(hints(field)) && before && before !== current && !fresh.includes(before)) fresh.unshift(before);
    }
    // Várias senhas sem nenhuma dica: duas é cadastro; três, troca.
    if (!fresh.length && !current && passwords.length > 1) fresh = passwords.slice(passwords.length === 2 ? 0 : 1);

    const password = current ?? passwords.find((field) => !fresh.includes(field));
    if (!password) return { kind: "cadastro", fresh, user: userFor(fresh[0], fields) };
    if (fresh.length) return { kind: "troca", password, fresh, user: null };
    return { kind: "login", password, user: userFor(password, fields) };
  }

  function write(field, value) {
    field.focus();
    field.value = value;
    field.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, inputType: "insertText", data: value }));
    field.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
  }

  /** A página inteira, até o topo, é do mesmo site? */
  function sameSite(origin) {
    try {
      for (let frame = window; ; frame = frame.parent) {
        // Lança se o quadro é de outro site, que é a resposta procurada.
        if (frame.location.origin !== origin) return false;
        if (frame === frame.parent) return true;
      }
    } catch {
      return false;
    }
  }

  /** Só diz o que há; não recebe segredo. */
  function look(origin) {
    return sameSite(origin) ? find().kind : null;
  }

  /** Escreve e devolve só um código. `data`: `user`, `password` ou `code`. */
  function fill(origin, data) {
    // Última conferência: a página pode ter mudado depois do clique.
    if (!sameSite(origin)) return "origem_mudou";
    const { kind, user, password, code } = find();
    if (kind === "codigo" && data.code) {
      if (code.length === 1) write(code[0], data.code);
      else code.forEach((field, index) => write(field, data.code[index] ?? ""));
      return "codigo";
    }
    if (kind === "usuario") {
      write(user, data.user);
      return "so_usuario";
    }
    if (!password) return kind === "cadastro" ? "cadastro" : "sem_campo";
    if (user) write(user, data.user);
    write(password, data.password);
    return user || kind === "troca" ? "preenchido" : "so_senha";
  }

  return { find, look, fill, write, sameSite };
})();
