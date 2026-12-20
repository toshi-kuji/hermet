import {WorkerEntrypoint} from "cloudflare:workers";
export default class extends WorkerEntrypoint {
  getIdentity() {
    const claims = this.ctx.props.jwtClaims;
    if (claims?.fail) throw new Error("fixture failure");
    return claims;
  }
}
