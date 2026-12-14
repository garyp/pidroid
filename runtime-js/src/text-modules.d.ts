// Markdown files imported as text (`import body from "./skill-body.md"`): the build loads `.md` as a text module
// (pidroid-bundle's `module_types`), so the default export is the file's text.
declare module "*.md" {
  const text: string;
  export default text;
}
