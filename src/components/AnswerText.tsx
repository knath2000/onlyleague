import type { ReactNode } from "react";

// Some models leave these headings unmarked, although the prompt asks for them by name.
const PLAIN_HEADING = /^(Build|Why|Skills\/Runes|Pivots):?$/;
const INLINE = /\*\*(.+?)\*\*|`([^`]+)`|\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g;

/** Bold, code and links as elements. Everything else stays plain text. */
function inline(text: string): ReactNode[] {
  const parts: ReactNode[] = [];
  let end = 0;
  for (const match of text.matchAll(INLINE)) {
    const [whole, bold, code, label, url] = match;
    parts.push(text.slice(end, match.index));
    end = match.index + whole.length;
    if (bold) {
      parts.push(<strong key={end}>{inline(bold)}</strong>);
    } else if (code) {
      parts.push(code);
    } else {
      parts.push(
        <span key={end} className="cite" title={url}>
          {label}
        </span>,
      );
    }
  }
  // While an answer is written, the end of a bold phrase may not be there yet.
  parts.push(text.slice(end).replace(/\*\*/g, ""));
  return parts;
}

/** The little Markdown that answers use: headings, lists, bold and links. */
export default function AnswerText({ text }: { text: string }) {
  // Hide a link that is still being written.
  const lines = text.replace(/\[([^\]\n]*)(\]\(?[^)\s]*)?$/, "$1").split("\n");
  return (
    <div className="answer">
      {lines.map((line, index) => {
        const content = line.trim();
        if (!content) {
          return null;
        }
        const heading =
          content.match(/^#{1,6}\s+(.*)$/)?.[1] ??
          content.match(/^\*\*([^*]+)\*\*:?$/)?.[1] ??
          content.match(PLAIN_HEADING)?.[0];
        if (heading) {
          return <h3 key={index}>{inline(heading.replace(/\*\*/g, ""))}</h3>;
        }
        const item = content.match(/^(?:[-*•]|(\d+\.))\s+(.*)$/);
        if (item) {
          return (
            <div key={index} className="answer-item">
              <span aria-hidden>{item[1] ?? "•"}</span>
              <span>{inline(item[2])}</span>
            </div>
          );
        }
        return <p key={index}>{inline(content)}</p>;
      })}
    </div>
  );
}
