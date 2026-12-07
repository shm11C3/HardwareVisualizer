import { useEffect, useState } from "react";
import { type Resolver, useForm, useWatch } from "react-hook-form";
import { useTranslation } from "react-i18next";
import { useBackgroundImage } from "@/hooks/appearance/useBgImage";

type UploadImageFormValues = { picture: File };

const ACCEPTED_IMAGE_TYPES: readonly string[] = ["image/jpeg", "image/png"];

type PictureProblem = "notSelected" | "format";

/** Names the rule the chosen value breaks, or `null` when it can be uploaded. */
const findPictureProblem = (picture: unknown): PictureProblem | null => {
  if (!(picture instanceof File)) return "notSelected";
  return ACCEPTED_IMAGE_TYPES.includes(picture.type) ? null : "format";
};

// Custom hook for image upload
export const useUploadImage = () => {
  const { t } = useTranslation();
  const [displayUrl, setDisplayUrl] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const { saveBackgroundImage, failures } = useBackgroundImage();

  const problemMessages: Record<PictureProblem, string> = {
    notSelected: t("pages.settings.backgroundImage.upload.errors.notSelected"),
    format: t("pages.settings.backgroundImage.upload.errors.format"),
  };

  // Hand-written rather than a schema library resolver: one field with two
  // rules does not justify carrying a validation dependency.
  const resolver: Resolver<UploadImageFormValues> = (values) => {
    const problem = findPictureProblem(values.picture);
    if (problem === null) return { values, errors: {} };
    return {
      values: {},
      errors: {
        picture: { type: problem, message: problemMessages[problem] },
      },
    };
  };

  const form = useForm<UploadImageFormValues>({
    resolver,
    defaultValues: {},
  });

  const onSubmit = async (values: UploadImageFormValues) => {
    if (isSubmitting) return;
    setIsSubmitting(true);

    try {
      // Keep the chosen file when the save failed, so the user can submit
      // again; the failure line under the control says why nothing changed.
      if (await saveBackgroundImage(values.picture)) {
        form.reset();
      }
    } finally {
      setIsSubmitting(false);
    }
  };

  const picture = useWatch({
    control: form.control,
    name: "picture",
  });

  const fileName = picture?.name ?? "";

  // The object URL holds the file in memory until it is revoked, so the Effect
  // that creates it also releases it when the picture changes or unmounts.
  useEffect(() => {
    if (!picture) {
      setDisplayUrl(null);
      return;
    }

    const url = URL.createObjectURL(picture);
    setDisplayUrl(url);
    return () => {
      URL.revokeObjectURL(url);
    };
  }, [picture]);

  return {
    form,
    picture,
    onSubmit,
    isSubmitting,
    saveFailed: failures.has("upload"),
    fileName,
    displayUrl,
  };
};
