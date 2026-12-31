export function WidgetHeading({ title }: { title?: string }) {
  return title ? <h4 className="mb-3 text-sm font-semibold text-foreground">{title}</h4> : null;
}
