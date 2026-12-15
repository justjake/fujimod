export function Breadcrumb(props: { parent: { href: string; label: string }; current: string }) {
  return (
    <nav class="site-breadcrumb" aria-label="Breadcrumb">
      <a href={props.parent.href}>{props.parent.label}</a>
      <span aria-hidden="true">›</span>
      <span aria-current="page">{props.current}</span>
    </nav>
  );
}
