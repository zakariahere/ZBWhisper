import type { ReactNode } from 'react'

/** `**bold**` and `` `code` `` inside a line. Everything else is rendered as plain text. */
function inline(text: string): ReactNode[] {
  return text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g).map((part, i) => {
    if (part.startsWith('**') && part.endsWith('**') && part.length > 4) return <strong key={i}>{part.slice(2, -2)}</strong>
    if (part.startsWith('`') && part.endsWith('`') && part.length > 2) return <code key={i} className="bk-code">{part.slice(1, -1)}</code>
    return part
  })
}

/**
 * The small slice of Markdown that meeting notes use: headings, bullets, task boxes and
 * paragraphs. Built as React elements, never as HTML strings, so a transcript cannot
 * inject markup into the window.
 */
export function Markdown({ source }: { source: string }) {
  const blocks: ReactNode[] = []
  let list: ReactNode[] = []
  const flush = () => {
    if (list.length > 0) {
      blocks.push(<ul key={`l${blocks.length}`}>{list}</ul>)
      list = []
    }
  }

  source.split(/\r?\n/).forEach((raw, i) => {
    const line = raw.trim()
    const heading = /^(#{1,4})\s+(.*)$/.exec(line)
    const task = /^[-*]\s+\[( |x|X)\]\s+(.*)$/.exec(line)
    const bullet = /^(?:[-*]|\d+\.)\s+(.*)$/.exec(line)
    if (heading) {
      flush()
      blocks.push(heading[1].length <= 2 ? <h3 key={i}>{inline(heading[2])}</h3> : <h4 key={i}>{inline(heading[2])}</h4>)
    } else if (task) {
      list.push(
        <li key={i} className="md__task">
          <span className={task[1] === ' ' ? 'md__box' : 'md__box md__box--done'} aria-hidden="true" />
          <span>{inline(task[2])}</span>
        </li>,
      )
    } else if (bullet) {
      list.push(<li key={i}>{inline(bullet[1])}</li>)
    } else if (line === '') {
      flush()
    } else {
      flush()
      blocks.push(<p key={i}>{inline(line)}</p>)
    }
  })
  flush()
  return <div className="md">{blocks}</div>
}
