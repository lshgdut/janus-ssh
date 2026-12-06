import { useTranslation } from "react-i18next";
import { Notice } from "@/components/ui/notice";

interface Props {
  error: Error | null;
  onDismiss: () => void;
}

/** A failed load, as a notice bar: soft danger background, icon, no
 *  coloured left border. */
export function ErrorBanner({ error, onDismiss }: Props) {
  const { t } = useTranslation();
  if (!error) return null;
  return (
    <Notice
      role="alert"
      tone="danger"
      title={error.message}
      onDismiss={onDismiss}
      dismissLabel={t("common.dismiss")}
      className="mb-4"
    />
  );
}
