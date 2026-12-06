import { useTranslation } from "react-i18next";
import { AlertTriangle, Info } from "lucide-react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";

interface ConfirmDialogProps {
  open: boolean;
  title: string;
  message: string;
  /** The verb of the action ("Delete"), not "OK". */
  confirmText?: string;
  cancelText?: string;
  variant?: "destructive" | "info";
  zIndex?: "base" | "nested" | "alert" | "top";
  pending?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

/**
 * A confirmation. Consequences that matter (data loss, a restart) are written
 * into the message; the confirm button names the action instead of saying
 * "OK".
 */
export function ConfirmDialog({
  open,
  title,
  message,
  confirmText,
  cancelText,
  variant = "destructive",
  zIndex = "alert",
  pending = false,
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  const { t } = useTranslation();
  const Icon = variant === "info" ? Info : AlertTriangle;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !pending) onCancel();
      }}
    >
      <DialogContent className="max-w-sm" zIndex={zIndex}>
        <DialogHeader className="gap-3">
          <DialogTitle className="flex items-center gap-2">
            <Icon
              aria-hidden="true"
              strokeWidth={1.5}
              className={
                variant === "info"
                  ? "h-5 w-5 text-fg-1"
                  : "h-5 w-5 text-danger"
              }
            />
            {title}
          </DialogTitle>
          <DialogDescription className="whitespace-pre-line leading-relaxed">
            {message}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="neutral" onClick={onCancel} disabled={pending}>
            {cancelText || t("common.cancel")}
          </Button>
          <Button
            variant={variant === "info" ? "solid" : "destructive"}
            disabled={pending}
            onClick={onConfirm}
          >
            {confirmText || t("common.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
