import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Sheet,
  SheetBody,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { PROJECT_COLORS, type Project } from "@/lib/schemas";
import { PROJECT_COLOR_CLASS } from "./ProjectGroup";

export interface ProjectFormValues {
  name: string;
  color: string;
  description: string | null;
}

interface Props {
  open: boolean;
  /** The project being edited — undefined means "create a new one". */
  project?: Project;
  onOpenChange: (open: boolean) => void;
  onSubmit: (values: ProjectFormValues) => void;
  busy?: boolean;
}

/** The form's own props — the drawer owns the open state, the form does not. */
interface FormProps {
  project?: Project;
  onSubmit: (values: ProjectFormValues) => void;
  onCancel: () => void;
  busy?: boolean;
}

export function ProjectEditor({
  open,
  project,
  onOpenChange,
  onSubmit,
  busy,
}: Props) {
  const { t } = useTranslation();
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent width={420} closeLabel={t("common.close")}>
        {/* Radix mounts the content only while it is open, so the form below
          * is a fresh component on every open: a cancelled draft is gone. */}
        <ProjectForm
          project={project}
          onSubmit={onSubmit}
          onCancel={() => onOpenChange(false)}
          busy={busy}
        />
      </SheetContent>
    </Sheet>
  );
}

function ProjectForm({
  project,
  onSubmit,
  onCancel,
  busy,
}: FormProps) {
  const { t } = useTranslation();
  const [name, setName] = useState(project?.name ?? "");
  const [color, setColor] = useState(project?.color ?? "slate");
  const [description, setDescription] = useState(project?.description ?? "");

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    onSubmit({
      name: name.trim(),
      color,
      description: description.trim() === "" ? null : description.trim(),
    });
  };

  return (
    <form
      onSubmit={submit}
      data-testid="project-editor"
      className="flex min-h-0 flex-1 flex-col"
    >
      <SheetHeader>
        <SheetTitle>
          {project ? t("projects.edit") : t("projects.new")}
        </SheetTitle>
        <SheetDescription>{t("projects.descriptionPlaceholder")}</SheetDescription>
      </SheetHeader>

      <SheetBody className="space-y-5">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="project-name">{t("projects.name")}</Label>
          <Input
            id="project-name"
            type="text"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div className="flex flex-col gap-1.5">
          <Label>{t("projects.color")}</Label>
          <div role="radiogroup" aria-label={t("projects.color")} className="flex gap-2">
            {PROJECT_COLORS.map((token) => (
              <button
                key={token}
                type="button"
                role="radio"
                aria-checked={color === token}
                aria-label={token}
                onClick={() => setColor(token)}
                className={`h-6 w-6 rounded-full ${
                  PROJECT_COLOR_CLASS[token] ?? "bg-fg-3"
                } ${color === token ? "ring-2 ring-ring ring-offset-2" : ""}`}
              />
            ))}
          </div>
        </div>

        <div className="flex flex-col gap-1.5">
          <Label htmlFor="project-description">{t("projects.description")}</Label>
          <Input
            id="project-description"
            type="text"
            value={description}
            placeholder={t("projects.descriptionPlaceholder")}
            onChange={(e) => setDescription(e.target.value)}
          />
        </div>
      </SheetBody>

      <SheetFooter>
        <Button type="button" variant="neutral" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" disabled={name.trim() === "" || busy}>
          {t("projects.save")}
        </Button>
      </SheetFooter>
    </form>
  );
}
