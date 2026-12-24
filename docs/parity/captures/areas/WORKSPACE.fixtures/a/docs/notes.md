# Release checklist

A markdown file rendered by the Preview as one dark reading column.

## Steps

1. Freeze the branch
2. Run the security scans
3. Tag the release

- [x] Changelog written
- [ ] Docs site updated

## Owners

| Area | Owner | Due |
| --- | --- | --- |
| Engine | Dana | Fri |
| Desktop | Lee | Mon |

```ts
export function bump(v: string): string {
  return v.replace(/\d+$/, (n) => String(Number(n) + 1));
}
```

## Unsafe bits stay text

Raw HTML: <script>alert('hi')</script> and <b>bold tag</b>

A [javascript link](javascript:alert(1)) and a [safe link](https://example.com/docs).

Inline data image: ![dot](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFklEQVR42mP8z8BQz0AEYBxVSF+FAAhKDveksOjmAAAAAElFTkSuQmCC)
