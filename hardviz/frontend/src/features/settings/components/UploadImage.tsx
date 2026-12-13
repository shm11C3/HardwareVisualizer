import {
  ImageSquareIcon,
  SpinnerIcon,
  UploadSimpleIcon,
} from "@phosphor-icons/react";
import type React from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Button, buttonVariants } from "@/components/ui/button";
import {
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
  useFormField,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { useUploadImage } from "@/features/settings/hooks/useUploadImageForm";
import { cn } from "@/lib/utils";

/**
 * The visible face of the file picker: a label for the visually hidden file
 * input, so a click opens the picker through the label itself. An invisible
 * input laid over a button only works while the input stays the top layer;
 * Transparent UI gives the button a backdrop filter, which puts it above the
 * input and swallowed every click (#1709).
 */
const FilePickerFace = ({ children }: { children: React.ReactNode }) => {
  const { formItemId } = useFormField();

  return (
    <label
      htmlFor={formItemId}
      className={cn(
        buttonVariants({ variant: "secondary" }),
        "flex h-full w-full items-center justify-start",
        "peer-focus-visible:ring-2 peer-focus-visible:ring-neutral-950 peer-focus-visible:ring-offset-2 dark:peer-focus-visible:ring-neutral-300",
      )}
    >
      {children}
    </label>
  );
};

export const UploadImage = () => {
  const {
    form,
    picture,
    onSubmit,
    isSubmitting,
    saveFailed,
    fileName,
    displayUrl,
  } = useUploadImage();
  const { t } = useTranslation();

  return (
    <Form {...form}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <FormField
          control={form.control}
          name="picture"
          render={({ field: { onChange, value, ...rest } }) => (
            <>
              <FormItem>
                <div className="flex items-center gap-4">
                  <div className="h-28">
                    <FormLabel className="mr-2 mb-2 block text-lg">
                      {t("pages.settings.backgroundImage.upload.name")}
                    </FormLabel>
                    <div className="h-10 w-80">
                      <FormControl>
                        <Input
                          type="file"
                          accept="image/png, image/jpeg"
                          className="peer sr-only"
                          {...rest}
                          onChange={(e) => {
                            onChange(e.target.files?.[0]);
                          }}
                        />
                      </FormControl>
                      <FilePickerFace>
                        {picture ? (
                          <span className="truncate">{fileName}</span>
                        ) : (
                          t(
                            "pages.settings.backgroundImage.upload.pleaseSelectAFile",
                          )
                        )}
                        {displayUrl ? (
                          <img
                            src={displayUrl}
                            alt=""
                            className="h-full w-full object-contain object-right"
                          />
                        ) : (
                          <ImageSquareIcon className="ml-auto object-contain" />
                        )}
                      </FilePickerFace>
                    </div>
                    <FormMessage />
                    {saveFailed && (
                      <ActionFailure
                        message={t(
                          "pages.settings.backgroundImage.errors.upload",
                        )}
                        className="mb-2"
                      />
                    )}
                    <FormDescription className="my-2">
                      {t("pages.settings.backgroundImage.upload.description")}
                    </FormDescription>
                  </div>
                  <div className="flex h-28 items-center">
                    <Button type="submit" disabled={!picture || isSubmitting}>
                      {t("pages.settings.backgroundImage.upload.confirm")}
                      {isSubmitting ? (
                        <SpinnerIcon className="ml-1 animate-spin" />
                      ) : (
                        <UploadSimpleIcon className="ml-1" />
                      )}
                    </Button>
                  </div>
                </div>
              </FormItem>
            </>
          )}
        />
      </form>
    </Form>
  );
};
