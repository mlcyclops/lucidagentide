interface Doc { path: string | null; readOnly: boolean }
export async function openIde(opts: { code: string }): Promise<void> {
  const lang = guessLanguage(opts.code); // a comment
  let n: number = 42;
  return;
}
