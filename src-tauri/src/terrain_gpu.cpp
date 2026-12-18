// Independent hardware compute device. Inputs are static map signatures and
// a 128-bit descriptor produced from the desktop capture by the Rust worker.
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <chrono>
#include <cstdint>
#include <mutex>
using Microsoft::WRL::ComPtr;

namespace {
constexpr char shader[] = R"(
StructuredBuffer<uint4> features : register(t0);
StructuredBuffer<uint2> ranges : register(t1);
RWStructuredBuffer<uint> result : register(u0);
cbuffer Query : register(b0) {
    uint4 pattern;
    uint4 mask;
    int polarity;
    uint total;
};
groupshared uint scores[128];
[numthreads(128,1,1)]
void main(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint2 range = ranges[group.x];
    uint best = 0xffffffff;
    for (uint i = lane; i < range.y; i += 128) {
        uint4 count = countbits((features[range.x+i] ^ pattern) & mask);
        uint d = count.x+count.y+count.z+count.w;
        uint error = polarity == 1 ? d : polarity == -1 ? total-d : min(d,total-d);
        best = min(best, (error << 24) | i);
    }
    scores[lane] = best;
    GroupMemoryBarrierWithGroupSync();
    [unroll] for (uint k = 64; k > 0; k >>= 1) {
        if (lane < k) scores[lane] = min(scores[lane],scores[lane+k]);
        GroupMemoryBarrierWithGroupSync();
    }
    if (lane == 0) result[group.x] = scores[0];
}
)";

struct Search {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11ComputeShader> kernel;
    ComPtr<ID3D11ShaderResourceView> features, ranges;
    ComPtr<ID3D11Buffer> params, output, staging;
    ComPtr<ID3D11UnorderedAccessView> results;

    bool upload(const void* data, UINT count, UINT stride, ID3D11ShaderResourceView** view) {
        D3D11_BUFFER_DESC desc = {};
        desc.ByteWidth = count*stride;
        desc.Usage = D3D11_USAGE_IMMUTABLE;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        desc.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
        desc.StructureByteStride = stride;
        D3D11_SUBRESOURCE_DATA initial = {data,0,0};
        ComPtr<ID3D11Buffer> buffer;
        return SUCCEEDED(device->CreateBuffer(&desc,&initial,&buffer)) &&
               SUCCEEDED(device->CreateShaderResourceView(buffer.Get(),nullptr,view));
    }

    bool init(const void* data, UINT count, const void* limits, UINT levels) {
        const D3D_FEATURE_LEVEL level = D3D_FEATURE_LEVEL_11_0;
        if (FAILED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,
            D3D11_SDK_VERSION,&device,nullptr,&context))) return false;
        ComPtr<ID3DBlob> code;
        if (FAILED(D3DCompile(shader,sizeof(shader)-1,nullptr,nullptr,nullptr,"main","cs_5_0",
                D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,nullptr)) ||
            FAILED(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),
                nullptr,&kernel))) return false;
        if (!upload(data,count,16,&features) || !upload(limits,levels,8,&ranges)) return false;
        D3D11_BUFFER_DESC desc = {};
        desc.ByteWidth = 48;
        desc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
        if (FAILED(device->CreateBuffer(&desc,nullptr,&params))) return false;
        desc.ByteWidth = levels*4;
        desc.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
        desc.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
        desc.StructureByteStride = 4;
        if (FAILED(device->CreateBuffer(&desc,nullptr,&output)) ||
            FAILED(device->CreateUnorderedAccessView(output.Get(),nullptr,&results))) return false;
        desc = {};
        desc.ByteWidth = levels*4;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        if (FAILED(device->CreateBuffer(&desc,nullptr,&staging))) return false;
        ID3D11ShaderResourceView* inputs[] = {features.Get(),ranges.Get()};
        context->CSSetShaderResources(0,2,inputs);
        context->CSSetShader(kernel.Get(),nullptr,0);
        context->CSSetConstantBuffers(0,1,params.GetAddressOf());
        context->CSSetUnorderedAccessViews(0,1,results.GetAddressOf(),nullptr);
        return true;
    }

    bool run(const void* query, UINT levels, void* out) {
        context->UpdateSubresource(params.Get(),0,nullptr,query,0,0);
        context->Dispatch(levels,1,1);
        context->CopyResource(staging.Get(),output.Get());
        context->Flush();
        D3D11_MAPPED_SUBRESOURCE map = {};
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(4);
        for (;;) {
            HRESULT status = context->Map(staging.Get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&map);
            if (SUCCEEDED(status)) break;
            if (status != DXGI_ERROR_WAS_STILL_DRAWING || std::chrono::steady_clock::now()>deadline)
                return false;
            SwitchToThread();
        }
        memcpy(out,map.pData,levels*4);
        context->Unmap(staging.Get(),0);
        return true;
    }
};
}

// Only the immutable high-zoom index is uploaded. Concurrent workers fall
// back to the CPU instead of queuing behind an occupied graphics device.
extern "C" bool terrain_gpu(const void* data, UINT count, const void* limits, UINT levels,
                             const void* query, void* out) {
    static std::mutex gate;
    std::unique_lock<std::mutex> guard(gate,std::try_to_lock);
    if (!guard) return false;
    static Search engine;
    static const void* const source = data;
    static const UINT capacity = levels;
    static bool ready = engine.init(data,count,limits,levels);
    if (!ready || data != source || levels != capacity) return false;
    ready = engine.run(query,levels,out);
    return ready;
}
