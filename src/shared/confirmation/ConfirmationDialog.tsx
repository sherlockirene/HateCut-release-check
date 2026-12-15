import * as AlertDialog from "@radix-ui/react-alert-dialog";
import type { ReactElement, ReactNode } from "react";
import "./ConfirmationDialog.css";

type Props = {
  trigger?: ReactElement;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  restoreFocus?: () => void;
  container?: HTMLElement | null;
  busy?: boolean;
  error?: string;
  title: string;
  description: string;
  confirmLabel: string;
  alternative?: { label: string; onClick(): void };
  destructive?: boolean;
  defaultOpen?: boolean;
  icon?: ReactNode;
  onConfirm: () => void;
};

export default function ConfirmationDialog({
  trigger,
  open,
  onOpenChange,
  restoreFocus,
  container,
  busy = false,
  error,
  title,
  description,
  confirmLabel,
  alternative,
  destructive = false,
  defaultOpen,
  icon,
  onConfirm,
}: Props) {
  return <AlertDialog.Root defaultOpen={defaultOpen} open={open} onOpenChange={onOpenChange}>
    {trigger && <AlertDialog.Trigger asChild>{trigger}</AlertDialog.Trigger>}
    <AlertDialog.Portal container={container}>
      <AlertDialog.Overlay className="confirmation-dialog-scrim" />
      <AlertDialog.Content
        className="confirmation-dialog"
        data-destructive={destructive}
        data-alternative={!!alternative}
        onEscapeKeyDown={event => { if (busy) event.preventDefault(); }}
        onCloseAutoFocus={restoreFocus && (event => {
          event.preventDefault();
          restoreFocus();
        })}
      >
        {icon && <div className="confirmation-dialog-icon" aria-hidden="true">{icon}</div>}
        <AlertDialog.Title className="confirmation-dialog-title">{title}</AlertDialog.Title>
        <AlertDialog.Description className="confirmation-dialog-description">{description}</AlertDialog.Description>
        {error && <p className="confirmation-dialog-error" role="alert">{error}</p>}
        <div className="confirmation-dialog-actions">
          <AlertDialog.Cancel
            className="confirmation-dialog-cancel"
            aria-disabled={busy}
            onClick={event => { if (busy) event.preventDefault(); }}
          >取消</AlertDialog.Cancel>
          {alternative && <button type="button" className="confirmation-dialog-cancel"
            disabled={busy} aria-disabled={busy}
            onClick={alternative.onClick}>{alternative.label}</button>}
          <AlertDialog.Action
            className="confirmation-dialog-confirm"
            aria-disabled={busy}
            onClick={event => {
              if (open !== undefined || busy) event.preventDefault();
              if (!busy) onConfirm();
            }}
          >{busy ? "处理中…" : confirmLabel}</AlertDialog.Action>
        </div>
      </AlertDialog.Content>
    </AlertDialog.Portal>
  </AlertDialog.Root>;
}
