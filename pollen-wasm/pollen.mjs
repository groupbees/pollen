/**
 * Run `pollen-wasm` for a host that fetches the sources, as asynchronously as
 * it needs to. The protocol is described in README.md.
 *
 * @typedef {object} Host
 * @property {(stdin: string) => string | Promise<string>} execute
 *   Run the WASI module once, in a new instance: `stdin` is its standard
 *   input, the result its standard output.
 * @property {(source: {url: string, revision: string, release?: string}) =>
 *   Promise<{root: string, commit: string}>} checkout
 *   Put the files of a git source in the module's filesystem.
 * @property {(source: {url: string, maxBytes: number}) =>
 *   Promise<{path: string, finalUrl?: string, contentType?: string}>} download
 *   Put the body of a URL in a file of the module's filesystem.
 *
 * @param {object} request The request, without its `sources`.
 * @param {Host} host
 * @returns {Promise<object>} The response, never a `missing` one.
 */
export async function run(request, host) {
  const sources = { git: [], downloads: [] };
  for (;;) {
    const response = JSON.parse(await host.execute(JSON.stringify({ ...request, sources })));
    if (response.status !== "missing") return response;
    await Promise.all(
      response.sources.map(async (source) => {
        if (source.type === "git") {
          const { root, commit } = await host.checkout(source);
          sources.git.push({ url: source.url, revision: source.revision, root, commit });
        } else {
          const { path, finalUrl, contentType } = await host.download(source);
          sources.downloads.push({ url: source.url, path, finalUrl, contentType });
        }
      }),
    );
  }
}
