export class HttpError extends Error {
  constructor(readonly status: number, message: string) {
    super(message);
  }
}

export const notFound = () => new HttpError(404, "There is nothing here.");
export const forbidden = () => new HttpError(403, "You are not allowed to do this.");
