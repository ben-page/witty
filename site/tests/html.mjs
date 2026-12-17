export function elements(root, tag) {
  return (root.childNodes ?? []).flatMap(child =>
    child.tagName === tag ? [child] : elements(child, tag));
}
export const attr = (node, name) => node.attrs.find(a => a.name === name)?.value;
export const text = node => node.value ?? node.childNodes.map(text).join('');
