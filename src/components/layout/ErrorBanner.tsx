import { useTranslation } from "react-i18next";

interface Props {
  error: Error | null;
  onDismiss: () => void;
}

export function ErrorBanner({ error, onDismiss }: Props) {
  const { t } = useTranslation();
  if (!error) return null;
  return (
    <div
      role="alert"
      className="m-4 p-3 bg-destructive/10 border border-destructive text-destructive rounded flex items-start justify-between"
    >
      <span>{error.message}</span>
      <button
        onClick={onDismiss}
        aria-label={t("common.dismiss")}
        className="ml-2 underline"
      >
        ×
      </button>
    </div>
  );
}
