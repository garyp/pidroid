import type React from "react";
import { useState } from "react";
import { CopyButton } from "./CopyButton";
import { useLongPress } from "./useLongPress";

/**
 * Wraps a message body and provides a low-emphasis copy affordance. The button
 * is hidden (opacity 0) until revealed:
 *  - pointer/desktop: CSS reveals on :hover / :focus-within (see styles.css)
 *  - touch: a long-press sets `revealed`, adding the `.revealed` class
 * Blur leaving the host hides it again so it doesn't linger after use.
 */
export function MessageActions({
  text,
  className,
  children,
}: {
  text: string;
  className?: string;
  children: React.ReactNode;
}) {
  const [revealed, setRevealed] = useState(false);
  const longPress = useLongPress(() => setRevealed(true));

  return (
    <div
      className={`msg-actions-host${revealed ? " revealed" : ""}${className ? ` ${className}` : ""}`}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setRevealed(false);
      }}
      {...longPress}
    >
      {children}
      <div className="msg-actions">
        <CopyButton text={text} />
      </div>
    </div>
  );
}
