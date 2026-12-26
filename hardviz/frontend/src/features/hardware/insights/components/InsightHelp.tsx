import { QuestionIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import type { InsightType } from "@/features/hardware/insights/types/insight";

const Section = ({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) => (
  <section className="space-y-2">
    <h3 className="font-semibold">{title}</h3>
    {children}
  </section>
);

/**
 * The Help button for one Insights tab. Every tab answers the same questions
 * in the same order: what it is, when to use it, how, what the values mean and
 * what it cannot tell. `InsightType` keys the text, so a new tab does not
 * compile until its help is written.
 */
export const InsightHelp = ({ type }: { type: InsightType }) => {
  const { t } = useTranslation();
  const topic = t(`pages.insights.help.topics.${type}`, {
    returnObjects: true,
  });

  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="shrink-0 gap-1"
        >
          <QuestionIcon size={18} aria-hidden />
          {t("pages.insights.help.button")}
        </Button>
      </DialogTrigger>
      <DialogContent className="max-h-[calc(100dvh-2rem)] max-w-2xl overflow-y-auto">
        <DialogHeader className="text-left">
          <DialogTitle className="pr-6 leading-normal">
            {t("pages.insights.help.title", {
              name: t(`pages.insights.${type}.title`),
            })}
          </DialogTitle>
          <DialogDescription className="text-foreground dark:text-foreground">
            {topic.overview}
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-5 text-sm leading-relaxed">
          <Section title={t("pages.insights.help.sections.useCases")}>
            <ul className="list-disc space-y-1 pl-5">
              {topic.useCases.map((text) => (
                <li key={text}>{text}</li>
              ))}
            </ul>
          </Section>
          <Section title={t("pages.insights.help.sections.steps")}>
            <ol className="list-decimal space-y-1 pl-5">
              {topic.steps.map((text) => (
                <li key={text}>{text}</li>
              ))}
            </ol>
          </Section>
          <Section title={t("pages.insights.help.sections.metrics")}>
            <dl className="space-y-2">
              {topic.metrics.map(({ term, meaning }) => (
                <div key={term}>
                  <dt className="font-medium">{term}</dt>
                  <dd className="text-muted-foreground">{meaning}</dd>
                </div>
              ))}
            </dl>
          </Section>
          <Section title={t("pages.insights.help.sections.limits")}>
            <ul className="list-disc space-y-1 pl-5">
              {topic.limits.map((text) => (
                <li key={text}>{text}</li>
              ))}
            </ul>
          </Section>
        </div>
      </DialogContent>
    </Dialog>
  );
};
