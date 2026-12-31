// Private, header-checked bridge: no FFmpeg struct layouts cross the Rust ABI.
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/imgutils.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>
#include <stdlib.h>
#include <stdio.h>
#include <math.h>

typedef int (*Cancel)(void *);
typedef struct {
    AVFormatContext *format;
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame, *near;
    AVBufferRef *card;
    enum AVPixelFormat on_card;
    struct SwsContext *scaler;
    int stream, draining;
    double offset, target, next_pts, frame_step;
    Cancel cancel;
    void *cancel_data;
} Decoder;

static int interrupted(void *opaque) {
    Decoder *d = opaque;
    return d->cancel && d->cancel(d->cancel_data);
}
static void message(char *buffer, size_t len, int code) {
    if (len) av_strerror(code, buffer, len);
}
void brackhorn_decoder_close(Decoder *d) {
    if (!d) return;
    sws_freeContext(d->scaler);
    av_frame_free(&d->frame);
    av_frame_free(&d->near);
    av_buffer_unref(&d->card);
    av_packet_free(&d->packet);
    avcodec_free_context(&d->codec);
    avformat_close_input(&d->format);
    free(d);
}
// The graphics card's own kind of picture when it can, and one from the processor otherwise (it's asked again when the card says no).
static enum AVPixelFormat choose(AVCodecContext *codec, const enum AVPixelFormat *all) {
    Decoder *d=codec->opaque;
    for (const enum AVPixelFormat *f=all;*f!=AV_PIX_FMT_NONE;f++) if (*f==d->on_card) return *f;
    for (const enum AVPixelFormat *f=all;*f!=AV_PIX_FMT_NONE;f++) {
        const AVPixFmtDescriptor *about=av_pix_fmt_desc_get(*f);
        if (about && !(about->flags&AV_PIX_FMT_FLAG_HWACCEL)) return *f;
    }
    return AV_PIX_FMT_NONE;
}
static void use_card(Decoder *d, const AVCodec *codec) {
    static const enum AVHWDeviceType kinds[]={AV_HWDEVICE_TYPE_VAAPI,AV_HWDEVICE_TYPE_CUDA,AV_HWDEVICE_TYPE_VDPAU};
    for (size_t k=0;k<sizeof(kinds)/sizeof(*kinds);k++) {
        for (int i=0;;i++) {
            const AVCodecHWConfig *config=avcodec_get_hw_config(codec,i);
            if (!config) break;
            if (config->device_type!=kinds[k] || !(config->methods&AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX)) continue;
            if (av_hwdevice_ctx_create(&d->card,kinds[k],NULL,NULL,0)<0) {d->card=NULL;break;}
            d->on_card=config->pix_fmt;d->codec->opaque=d;d->codec->get_format=choose;
            d->codec->hw_device_ctx=av_buffer_ref(d->card);
            return;
        }
    }
}
// Whether the last picture came from the graphics card.
int brackhorn_decoder_card(Decoder *d) { return d->card && d->codec->pix_fmt==d->on_card; }
Decoder *brackhorn_decoder_open(const char *path, int card, Cancel cancel, void *data, char *error, size_t len) {
    Decoder *d = calloc(1, sizeof(*d));
    if (!d) { message(error,len,AVERROR(ENOMEM)); return NULL; }
    d->cancel=cancel; d->cancel_data=data;
    d->format=avformat_alloc_context();
    if (!d->format) { brackhorn_decoder_close(d); message(error,len,AVERROR(ENOMEM)); return NULL; }
    d->format->interrupt_callback=(AVIOInterruptCB){interrupted,d};
    int result=avformat_open_input(&d->format,path,NULL,NULL);
    if (result<0) goto fail;
    result=avformat_find_stream_info(d->format,NULL);
    if (result<0) goto fail;
    const AVCodec *codec=NULL;
    result=av_find_best_stream(d->format,AVMEDIA_TYPE_VIDEO,-1,-1,&codec,0);
    if (result<0) goto fail;
    d->stream=result;
    AVRational rate=av_guess_frame_rate(d->format,d->format->streams[d->stream],NULL);
    d->frame_step=rate.num>0 && rate.den>0 ? av_q2d(av_inv_q(rate)) : 1.0/30.0;
    AVStream *stream=d->format->streams[d->stream];
    d->offset=stream->start_time==AV_NOPTS_VALUE ?
        (d->format->start_time==AV_NOPTS_VALUE ? 0.0 : (double)d->format->start_time/AV_TIME_BASE) :
        stream->start_time*av_q2d(stream->time_base);
    for (unsigned i=0;i<d->format->nb_streams;i++) if ((int)i!=d->stream) d->format->streams[i]->discard=AVDISCARD_ALL;
    d->codec=avcodec_alloc_context3(codec);
    if (!d->codec) { result=AVERROR(ENOMEM); goto fail; }
    result=avcodec_parameters_to_context(d->codec,stream->codecpar);
    if (result<0) goto fail;
    d->on_card=AV_PIX_FMT_NONE;
    // Small ones are quicker without the way to the card and back.
    if (card && (int64_t)stream->codecpar->width*stream->codecpar->height>1280*720) use_card(d,codec);
    d->codec->thread_count=4;
    d->codec->thread_type=FF_THREAD_SLICE;
    result=avcodec_open2(d->codec,codec,NULL);
    if (result<0) goto fail;
    d->packet=av_packet_alloc();d->frame=av_frame_alloc();d->near=av_frame_alloc();
    if (!d->packet || !d->frame || !d->near) { result=AVERROR(ENOMEM); goto fail; }
    d->cancel=NULL;d->cancel_data=NULL;
    return d;
fail:
    message(error,len,result);brackhorn_decoder_close(d);return NULL;
}
int brackhorn_decoder_seek(Decoder *d, double seconds, Cancel cancel, void *data, char *error, size_t len) {
    d->cancel=cancel;d->cancel_data=data;
    AVStream *stream=d->format->streams[d->stream];
    int64_t target=llround((seconds+d->offset)/av_q2d(stream->time_base));
    int result=av_seek_frame(d->format,d->stream,target,AVSEEK_FLAG_BACKWARD);
    if (result>=0) {
        avcodec_flush_buffers(d->codec);
        av_packet_unref(d->packet);av_frame_unref(d->frame);
        d->draining=0;d->target=seconds;d->next_pts=seconds;
    } else message(error,len,result);
    d->cancel=NULL;d->cancel_data=NULL;
    return result;
}
int brackhorn_decoder_next(Decoder *d, unsigned char *rgba, int width, int height, double *seconds, Cancel cancel, void *data, char *error, size_t len) {
    d->cancel=cancel;d->cancel_data=data;
    int result=0;
    while (!interrupted(d)) {
        result=avcodec_receive_frame(d->codec,d->frame);
        if (result==0) {
            AVFrame *frame=d->frame;
            double pts=frame->best_effort_timestamp==AV_NOPTS_VALUE ? d->next_pts :
                frame->best_effort_timestamp*av_q2d(d->format->streams[d->stream]->time_base)-d->offset;
            d->next_pts=pts+d->frame_step;
            // Decode forward from the preceding keyframe without displaying
            // stale pre-seek pictures. Keep the original stream timestamps.
            if (pts+0.00001<d->target) {av_frame_unref(frame);continue;}
            if (d->card && frame->format==d->on_card) {
                av_frame_unref(d->near);
                result=av_hwframe_transfer_data(d->near,frame,0);
                if (result>=0) result=av_frame_copy_props(d->near,frame);
                av_frame_unref(frame);
                if (result<0) break;
                frame=d->near;
            }
            d->scaler=sws_getCachedContext(d->scaler,frame->width,frame->height,frame->format,width,height,AV_PIX_FMT_RGBA,SWS_BILINEAR,NULL,NULL,NULL);
            if (!d->scaler) {result=AVERROR(ENOMEM);break;}
            int cs=frame->colorspace==AVCOL_SPC_BT709 ? SWS_CS_ITU709 :
                (frame->colorspace==AVCOL_SPC_BT2020_NCL || frame->colorspace==AVCOL_SPC_BT2020_CL ? SWS_CS_BT2020 : SWS_CS_DEFAULT);
            const int *coeff=sws_getCoefficients(cs);
            sws_setColorspaceDetails(d->scaler,coeff,frame->color_range==AVCOL_RANGE_JPEG,coeff,1,0,1<<16,1<<16);
            uint8_t *dest[4]={rgba,NULL,NULL,NULL};int stride[4]={width*4,0,0,0};
            result=sws_scale(d->scaler,(const uint8_t *const *)frame->data,frame->linesize,0,frame->height,dest,stride);
            av_frame_unref(frame);
            if (result<0) break;
            *seconds=pts;result=1;goto done;
        }
        if (result==AVERROR_EOF) {result=0;goto done;}
        if (result!=AVERROR(EAGAIN)) break;
        if (d->draining) {result=0;goto done;}
        do {
            result=av_read_frame(d->format,d->packet);
            if (result<0) break;
            if (d->packet->stream_index==d->stream) break;
            av_packet_unref(d->packet);
        } while (!interrupted(d));
        if (interrupted(d)) {result=AVERROR_EXIT;break;}
        if (result<0) {
            if (result!=AVERROR_EOF) break;
            result=avcodec_send_packet(d->codec,NULL);d->draining=1;
        } else {
            result=avcodec_send_packet(d->codec,d->packet);
            av_packet_unref(d->packet);
        }
        if (result<0 && result!=AVERROR(EAGAIN)) break;
    }
    if (interrupted(d)) result=AVERROR_EXIT;
    if (result<0) message(error,len,result);
done:
    d->cancel=NULL;d->cancel_data=NULL;
    return result;
}
