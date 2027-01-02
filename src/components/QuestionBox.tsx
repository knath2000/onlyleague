type Props = {
  value: string;
  onChange: (value: string) => void;
  onSubmit: () => void;
  onStop: () => void;
  /** Nothing can be typed yet. */
  disabled: boolean;
  canSend: boolean;
  streaming: boolean;
  placeholder: string;
};

/** The question field with its button, which turns into Stop while an answer is written. */
export default function QuestionBox({
  value,
  onChange,
  onSubmit,
  onStop,
  disabled,
  canSend,
  streaming,
  placeholder,
}: Props) {
  return (
    <div className="composer-row">
      <input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.nativeEvent.isComposing) {
            onSubmit();
          }
        }}
        disabled={disabled}
        aria-label="Question"
        placeholder={placeholder}
      />
      {streaming ? (
        <button
          className="send stop"
          onClick={onStop}
          aria-label="Stop"
          title="Stop"
        >
          <span aria-hidden />
        </button>
      ) : (
        <button
          className="send"
          onClick={onSubmit}
          disabled={!canSend}
          aria-label="Send"
          title="Send"
        >
          <svg viewBox="0 0 16 16" aria-hidden>
            <path d="M8 13V3.5M3.8 7.4 8 3.2l4.2 4.2" />
          </svg>
        </button>
      )}
    </div>
  );
}
