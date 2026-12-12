import { Show } from 'solid-js';

export function Breadcrumb(props: { parent?: { href: string; label: string }; current: string }) {
  return (
    <nav class="site-breadcrumb" aria-label="Breadcrumb">
      <a href="/">Fujimod</a>
      <span aria-hidden="true">›</span>
      <Show when={props.parent}>
        {(parent) => (
          <>
            <a href={parent().href}>{parent().label}</a>
            <span aria-hidden="true">›</span>
          </>
        )}
      </Show>
      <span aria-current="page">{props.current}</span>
    </nav>
  );
}
