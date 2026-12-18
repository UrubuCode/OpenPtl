/**
 * Roda DENTRO da página, injetada por `scripting.executeScript`. Precisa ser
 * autocontida: nada de fora da função existe lá.
 *
 * Devolve só um código; a senha nunca volta.
 */
export function fillLogin(origin, username, password) {
  // Última conferência: a aba pode ter mudado de site depois do clique.
  if (location.origin !== origin) return "origem_mudou";

  const usable = (field) =>
    !field.disabled &&
    !field.readOnly &&
    field.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) &&
    field.getBoundingClientRect().width > 1 &&
    field.getBoundingClientRect().height > 1;

  const write = (field, value) => {
    field.focus();
    field.value = value;
    field.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText" }));
    field.dispatchEvent(new Event("change", { bubbles: true }));
  };

  const inputs = [...document.querySelectorAll("input")].filter(usable);
  // `new-password` é cadastro ou troca de senha, não login.
  const secret = inputs.find(
    (field) => field.type === "password" && field.autocomplete !== "new-password",
  );
  if (!secret) return "sem_campo_de_senha";

  const before = inputs
    .slice(0, inputs.indexOf(secret))
    .filter((field) => ["text", "email", "tel"].includes(field.type))
    .filter((field) => field.form === secret.form);
  const user = before.find((field) => field.autocomplete.includes("username")) ?? before.at(-1);

  if (user) write(user, username);
  write(secret, password);
  return user ? "preenchido" : "so_senha";
}
