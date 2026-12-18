// Único ponto que conhece as diferenças de API entre os navegadores.

export const api = globalThis.browser ?? globalThis.chrome;
